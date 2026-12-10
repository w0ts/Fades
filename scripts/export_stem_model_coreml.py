"""Exports the 3.9 s window model as a Core ML package (fp16) and compiles it.

The same network as scripts/export_stem_model_short.py (the `Core` module: the
network without its spectral parts, the app computes the spectra, see
crates/separate/src/spectral.rs), traced with torch.jit and converted with
coremltools: ML program, iOS 16, float16 weights and compute, static shapes.
Measured on the Mac (2026-12-09): 867 MiB peak footprint (Python included),
0.04 s a window on CPU and GPU, 45 to 66 dB against the fp32 ONNX, 92 MB.

Needs (a venv of its own, Python 3.11; coremltools 9 supports torch up to 2.7):

    python -m venv venv && . venv/bin/activate
    pip install "torch==2.7.0" "coremltools==9.0" demucs "numpy==2.2.6"

numpy 2.4 and later fail in coremltools 9 ("only 0-dimensional arrays can be
converted to Python scalars"), so numpy is pinned (measured 2026-12-09).

Run it from the repo root (it imports the `Core` module next to it):

    python scripts/export_stem_model_coreml.py 171990 out/

It writes `out/htdemucs_core_171990.mlpackage` and, with Xcode's tools on the
PATH (`xcrun coremlcompiler`), `out/htdemucs_core_171990.mlmodelc`: the compiled
folder is what the app loads (crates/separate/src/coreml). Compiling ahead of
time saves the first start the 5 s Core ML needs to do it.

Inputs and outputs keep the ONNX model's names: `mix` [1, 2, N], `spec`
[1, 4, 2048, ceil(N / 1024)]; `spec_stems`, `wave_stems`.
"""
import os
import shutil
import subprocess
import sys

import numpy as np
import torch


def build(seg: int):
    from demucs.pretrained import get_model

    sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
    from export_stem_model_short import Core  # the script next to this one

    torch.set_num_threads(2)
    torch.backends.mha.set_fastpath_enabled(False)
    bag = get_model("htdemucs")
    model = bag.models[0] if hasattr(bag, "models") else bag
    model.eval()
    core = Core(model).eval()
    frames = -(-seg // 1024)
    mix = torch.randn(1, 2, seg)
    spec = torch.randn(1, 4, 2048, frames)
    with torch.no_grad():
        traced = torch.jit.trace(core, (mix, spec), strict=False)
    return traced, mix, spec


def convert(traced, mix, spec):
    import coremltools as ct

    ml = ct.convert(
        traced,
        inputs=[
            ct.TensorType(name="mix", shape=tuple(mix.shape), dtype=np.float32),
            ct.TensorType(name="spec", shape=tuple(spec.shape), dtype=np.float32),
        ],
        outputs=[ct.TensorType(name="spec_stems"), ct.TensorType(name="wave_stems")],
        convert_to="mlprogram",
        minimum_deployment_target=ct.target.iOS16,
        compute_precision=ct.precision.FLOAT16,
        compute_units=ct.ComputeUnit.CPU_AND_GPU,
    )
    return ml


def compile_package(package: str, out_dir: str) -> str | None:
    if shutil.which("xcrun") is None:
        print("no xcrun: the .mlmodelc is not made")
        return None
    subprocess.run(["xcrun", "coremlcompiler", "compile", package, out_dir], check=True)
    compiled = os.path.join(out_dir, os.path.basename(package).removesuffix(".mlpackage") + ".mlmodelc")
    return compiled if os.path.isdir(compiled) else None


def main() -> None:
    seg = int(sys.argv[1])
    out_dir = sys.argv[2]
    os.makedirs(out_dir, exist_ok=True)
    traced, mix, spec = build(seg)
    ml = convert(traced, mix, spec)
    package = os.path.join(out_dir, f"htdemucs_core_{seg}.mlpackage")
    ml.save(package)
    print("saved", package)
    compiled = compile_package(package, out_dir)
    if compiled:
        print("compiled", compiled)


if __name__ == "__main__":
    main()
