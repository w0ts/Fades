"""Dynamic int8 quantisation of the 3.9 s stem model (MatMul/Gemm only).

    python scripts/quantize_stem_model.py htdemucs_core_171990.onnx htdemucs_core_171990_int8mm.onnx

Needs onnxruntime. Measured on the Mac (2026-12-07): 82 MB instead of 171 MB,
about 150 MB less peak memory, speed unchanged, stems 25 to 50 dB below the
fp32 output on audible stems. Do NOT add Conv to the list: the stems become
noise (SNR about 0 dB).
"""
import os, sys
from onnxruntime.quantization import QuantType, quantize_dynamic

src, dst = sys.argv[1], sys.argv[2]
quantize_dynamic(src, dst, op_types_to_quantize=["MatMul", "Gemm"], weight_type=QuantType.QInt8)
print(dst, os.path.getsize(dst))
