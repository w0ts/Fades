"""Builds the audio-similarity model file, clap_audio.onnx.

Downloads the CLAP model (laion/clap-htsat-fused, Apache-2.0) from Hugging
Face at a fixed revision and exports its audio encoder to ONNX, with the
output scaled to unit length, so the app needs only the ONNX runtime. The
app computes the encoder's input itself (`fades_analysis::embedding`).

Usage (needs torch, transformers and onnx; nothing is installed in the repo):

    uv run --with torch --with transformers --with onnx --with huggingface_hub \\
        python scripts/export_similarity_model.py OUT_DIR

Prints the file's SHA-256 and size, which go in
`crates/separate/src/embed.rs` (MODEL_SHA256, MODEL_SIZE).
"""

from __future__ import annotations

import hashlib
import sys
from pathlib import Path

REPO = "laion/clap-htsat-fused"
REVISION = "365dea6ef167def6676140ed93bbc43f84dabb28"


def export(out_dir: Path) -> Path:
    import torch
    from huggingface_hub import snapshot_download
    from transformers import ClapModel

    source = out_dir / "source"
    snapshot_download(repo_id=REPO, revision=REVISION, local_dir=str(source))
    model = ClapModel.from_pretrained(str(source)).eval()

    class AudioEncoder(torch.nn.Module):
        def __init__(self, m: ClapModel) -> None:
            super().__init__()
            self.m = m

        def forward(self, input_features: torch.Tensor, is_longer: torch.Tensor) -> torch.Tensor:
            out = self.m.get_audio_features(input_features=input_features, is_longer=is_longer)
            emb = out.pooler_output if hasattr(out, "pooler_output") else out
            return emb / emb.norm(dim=-1, keepdim=True)

    # Four mel views of 1001 frames by 64 bands; is_longer is True so the
    # trace keeps the four-view branch the app always feeds.
    features = torch.randn(1, 4, 1001, 64, dtype=torch.float32) * 0.1
    longer = torch.ones(1, 1, dtype=torch.bool)
    path = out_dir / "clap_audio.onnx"
    torch.onnx.export(
        AudioEncoder(model).eval(),
        (features, longer),
        str(path),
        input_names=["input_features", "is_longer"],
        output_names=["audio_embedding"],
        dynamic_axes={
            "input_features": {0: "batch", 2: "frames"},
            "is_longer": {0: "batch"},
            "audio_embedding": {0: "batch"},
        },
        opset_version=17,
        do_constant_folding=True,
        # The newer exporter cannot follow the model's data-dependent branch.
        dynamo=False,
    )
    return path


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    out_dir = Path(sys.argv[1])
    out_dir.mkdir(parents=True, exist_ok=True)
    path = export(out_dir)
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    print(f"{path}\nMODEL_SHA256 = {digest}\nMODEL_SIZE = {path.stat().st_size}")


if __name__ == "__main__":
    main()
