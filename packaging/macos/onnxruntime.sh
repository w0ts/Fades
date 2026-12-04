#!/usr/bin/env bash
# Usage: packaging/macos/onnxruntime.sh <dir>
#
# Puts the universal (Apple Silicon and Intel) ONNX Runtime library that stem
# separation loads on macOS in <dir>/libonnxruntime.dylib, checked by SHA-256.
# The release copies it into Fades.app/Contents/Frameworks; for development,
# point it at target/debug or target/release.
set -euo pipefail

[[ $# -eq 1 ]] || { echo "usage: $0 <dir>" >&2; exit 1; }
dir="$1"

# The newest official build with an Intel slice. It runs on macOS 13.4 and
# later (MIN_MACOS in crates/separate/src/runtime.rs). Microsoft's NuGet
# package carries the Apple Silicon and Intel libraries apart; they are joined
# into one universal library here.
version=1.23.2
name="microsoft.ml.onnxruntime.$version"
sha256=25fe172f7fcdf34f2b5b02c8b997f6b88abc282956849d4af4335af23d0c4e4a

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

curl -fsSL -o "$tmp/$name.nupkg" \
    "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/$version/$name.nupkg"
echo "$sha256  $tmp/$name.nupkg" | shasum -a 256 -c - >/dev/null
unzip -q "$tmp/$name.nupkg" 'runtimes/osx-*/native/libonnxruntime.dylib' -d "$tmp"
mkdir -p "$dir"
lipo -create \
    "$tmp/runtimes/osx-arm64/native/libonnxruntime.dylib" \
    "$tmp/runtimes/osx-x64/native/libonnxruntime.dylib" \
    -output "$dir/libonnxruntime.dylib"
