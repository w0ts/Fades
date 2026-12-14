"""Builds the beat model file, beat_this_final0.onnx.

The beat-tracking model "Beat This!" (code and weights MIT, CPJKU/beat_this)
exported to ONNX for one 30-second window: the app computes the log-mel
spectrogram it reads, cuts the windows and picks the beats itself
(`crates/analysis/src/beats`).

    spect     [1, 1500, 128]   log-mel frames, 50 a second
    beat      [1, 1500]        beat logits per frame
    downbeat  [1, 1500]        downbeat logits per frame

The export is checked against PyTorch on a random window (largest
difference printed, about 1e-5) and the file's SHA-256 and size are
printed; they go in `crates/separate/src/beats.rs` (`MODEL_SHA256`,
`MODEL_SIZE`).

Usage (nothing is installed in the repo):

    git clone https://github.com/CPJKU/beat_this SRC
    git -C SRC checkout b95c8ab0c58c2d9fcfd40508ae8dffbc05ac4f5c
    OMP_NUM_THREADS=4 uv run --python 3.12 --with torch==2.15.0 \\
        --with torchaudio==2.11.1 --with onnx==1.23.2 --with onnxscript==0.7.2 \\
        --with onnxruntime==1.32.0 --with einops==0.8.2 \\
        --with rotary-embedding-torch==0.9.2 --with soxr==1.2.0 \\
        --with numpy==2.5.5 python scripts/export_beat_model.py SRC OUT_DIR

The checkpoints are downloaded from the authors' published address and
checked by their SHA-256 before use.
"""

from __future__ import annotations

import hashlib
import sys
import urllib.request
from pathlib import Path

CHECKPOINTS = "https://cloud.cp.jku.at/public.php/dav/files/7ik4RrBKTS273gp"
SIZES = {
    "final0": "8c328b45f59d8dd3dff219253ff6a8d6482be57d0133a29140e2febbf8eb8331",
}
WINDOW = 1500
BANDS = 128


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def checkpoint(name: str, out: Path) -> Path:
    path = out / f"{name}.ckpt"
    if not path.exists():
        urllib.request.urlretrieve(f"{CHECKPOINTS}/{name}.ckpt", path)
    if sha256(path) != SIZES[name]:
        sys.exit(f"{path}: unexpected SHA-256")
    return path


def export(name: str, out: Path) -> None:
    import numpy as np
    import onnxruntime
    import torch
    from beat_this.inference import load_model

    class Logits(torch.nn.Module):
        def __init__(self, model):
            super().__init__()
            self.model = model

        def forward(self, spect):
            found = self.model(spect)
            return found["beat"], found["downbeat"]

    model = Logits(load_model(str(checkpoint(name, out)), "cpu")).eval()
    window = torch.randn(1, WINDOW, BANDS).abs() * 3
    with torch.inference_mode():
        beat, downbeat = model(window)
    path = out / f"beat_this_{name}.onnx"
    torch.onnx.export(
        model,
        (window,),
        str(path),
        input_names=["spect"],
        output_names=["beat", "downbeat"],
        opset_version=17,
        dynamo=False,
    )
    session = onnxruntime.InferenceSession(str(path), providers=["CPUExecutionProvider"])
    b, d = session.run(None, {"spect": window.numpy()})
    diff = max(np.abs(b - beat.numpy()).max(), np.abs(d - downbeat.numpy()).max())
    print(f"{path.name}: largest difference {diff:.2e}")
    print(f"  sha256 {sha256(path)}  size {path.stat().st_size}")


def main() -> None:
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    sys.path.insert(0, sys.argv[1])
    out = Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    for name in SIZES:
        export(name, out)


if __name__ == "__main__":
    main()
