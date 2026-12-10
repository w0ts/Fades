"""Exports the 3.9 s window model for iOS (htdemucs_core_171990.onnx).

Straight from the demucs package (htdemucs checkpoint, MIT), fp32, no graph
rewrites: the network only, like scripts/export_stem_model.py (the app computes
the spectra, crates/separate/src/spectral.rs). Needs torch, demucs and onnx:

    python scripts/export_stem_model_short.py 171990 htdemucs_core_171990.onnx

Then hash it (shasum -a 256) for crates/separate/src/model.rs and attach it
to the models release under that name.
"""
import sys, os, torch, numpy as np
from demucs.pretrained import get_model
class Core(torch.nn.Module):
    def __init__(s, m):
        super().__init__(); s.m = m
    def forward(s, mix, spec):
        m = s.m
        x = spec
        B, C, Fq, T = x.shape
        mean = x.mean(dim=(1, 2, 3), keepdim=True); std = x.std(dim=(1, 2, 3), keepdim=True)
        x = (x - mean) / (1e-5 + std)
        xt = mix
        meant = xt.mean(dim=(1, 2), keepdim=True); stdt = xt.std(dim=(1, 2), keepdim=True)
        xt = (xt - meant) / (1e-5 + stdt)
        saved, saved_t, lengths, lengths_t = [], [], [], []
        for idx, encode in enumerate(m.encoder):
            lengths.append(x.shape[-1]); inject = None
            if idx < len(m.tencoder):
                lengths_t.append(xt.shape[-1]); tenc = m.tencoder[idx]; xt = tenc(xt)
                if not tenc.empty: saved_t.append(xt)
                else: inject = xt
            x = encode(x, inject)
            if idx == 0 and m.freq_emb is not None:
                frs = torch.arange(x.shape[-2])
                emb = m.freq_emb(frs).t()[None, :, :, None].expand_as(x)
                x = x + m.freq_emb_scale * emb
            saved.append(x)
        if m.crosstransformer:
            if m.bottom_channels:
                b, c, f, t = x.shape
                x = x.reshape(b, c, f * t); x = m.channel_upsampler(x); x = x.reshape(b, -1, f, t)
                xt = m.channel_upsampler_t(xt)
            x, xt = m.crosstransformer(x, xt)
            if m.bottom_channels:
                x = x.reshape(b, -1, f * t); x = m.channel_downsampler(x); x = x.reshape(b, -1, f, t)
                xt = m.channel_downsampler_t(xt)
        for idx, decode in enumerate(m.decoder):
            skip = saved.pop(-1)
            x, pre = decode(x, skip, lengths.pop(-1))
            offset = m.depth - len(m.tdecoder)
            if idx >= offset:
                tdec = m.tdecoder[idx - offset]; length_t = lengths_t.pop(-1)
                if tdec.empty:
                    pre = pre[:, :, 0]; xt, _ = tdec(pre, None, length_t)
                else:
                    skip = saved_t.pop(-1); xt, _ = tdec(xt, skip, length_t)
        S = len(m.sources)
        x = x.view(B, S, -1, Fq, T) * std[:, None] + mean[:, None]
        xt = xt.view(B, S, -1, mix.shape[-1]) * stdt[:, None] + meant[:, None]
        return x, xt
if __name__ == "__main__":
    seg = int(sys.argv[1]); out = sys.argv[2]
    torch.set_num_threads(4); torch.backends.mha.set_fastpath_enabled(False)
    bag = get_model('htdemucs'); m = bag.models[0] if hasattr(bag, 'models') else bag
    m.eval(); core = Core(m).eval()
    T = -(-seg // 1024)
    mix = torch.randn(1, 2, seg); spec = torch.randn(1, 4, 2048, T)
    with torch.no_grad():
        y = core(mix, spec); print([t.shape for t in y])
        torch.onnx.export(core, (mix, spec), out, input_names=["mix", "spec"], output_names=["spec_stems", "wave_stems"], opset_version=17, dynamo=False)
    print("ok", out, os.path.getsize(out))
