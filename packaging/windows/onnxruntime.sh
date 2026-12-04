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

# Microsoft's official build, from its NuGet package: it picks the fastest
# code for the processor while it runs, so it also works on processors
# without AVX2.
version=1.23.2
name="microsoft.ml.onnxruntime.$version"
sha256=25fe172f7fcdf34f2b5b02c8b997f6b88abc282956849d4af4335af23d0c4e4a

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

curl -fsSL -o "$tmp/$name.nupkg" \
    "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/$version/$name.nupkg"
echo "$sha256  $tmp/$name.nupkg" | sha256sum -c - >/dev/null
unzip -q "$tmp/$name.nupkg" runtimes/win-x64/native/onnxruntime.dll -d "$tmp"
mkdir -p "$dir"
cp "$tmp/runtimes/win-x64/native/onnxruntime.dll" "$dir/onnxruntime.dll"
