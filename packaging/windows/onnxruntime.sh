#!/usr/bin/env bash
# Usage: packaging/windows/onnxruntime.sh <dir>
#
# Puts the ONNX Runtime library that stem separation loads on Windows in
# <dir>/onnxruntime.dll, checked by SHA-256. The installer ships it next to
# Fades.exe (packaging/windows/runtime.sh); for development, point it at
# target/debug or target/release.
set -euo pipefail

[[ $# -eq 1 ]] || { echo "usage: $0 <dir>" >&2; exit 1; }
dir="$1"

# Microsoft's official build with DirectML, from its NuGet package (MIT): it
# picks the fastest code for the processor while it runs, so it also works on
# processors without AVX2, and separates on any DirectX 12 graphics card.
# DirectML.dll itself is not shipped: the copy that comes with Windows
# (System32) is used, and without it stems run on the processor.
version=1.23.0
name="microsoft.ml.onnxruntime.directml.$version"
sha256=a33ec2382b3c440bab74042a135733bb6e5085f293b908d3997688a58fe307e7

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

curl -fsSL -o "$tmp/$name.nupkg" \
    "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime.directml/$version/$name.nupkg"
echo "$sha256  $tmp/$name.nupkg" | sha256sum -c - >/dev/null
unzip -q "$tmp/$name.nupkg" runtimes/win-x64/native/onnxruntime.dll -d "$tmp"
mkdir -p "$dir"
cp "$tmp/runtimes/win-x64/native/onnxruntime.dll" "$dir/onnxruntime.dll"
