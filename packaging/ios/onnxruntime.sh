#!/usr/bin/env bash
# Usage: packaging/ios/onnxruntime.sh <dir>
#
# Puts the ONNX Runtime library that stem separation loads on iOS in
# <dir>/libonnxruntime.dylib (arm64, devices only), checked by SHA-256.
# scripts/ios-bundle.sh copies it into Fades.app/Frameworks.
set -euo pipefail

[[ $# -eq 1 ]] || { echo "usage: $0 <dir>" >&2; exit 1; }
dir="$1"

# Microsoft's NuGet package carries the iOS runtime as a static archive (in an
# xcframework); the app loads the runtime at run time, like on the other
# systems, so the archive is linked here into a dynamic library. The same
# package and checksum as packaging/macos/onnxruntime.sh. MIT licence.
version=1.23.2
name="microsoft.ml.onnxruntime.$version"
sha256=25fe172f7fcdf34f2b5b02c8b997f6b88abc282956849d4af4335af23d0c4e4a

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

curl -fsSL -o "$tmp/$name.nupkg" \
    "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/$version/$name.nupkg"
echo "$sha256  $tmp/$name.nupkg" | shasum -a 256 -c - >/dev/null
unzip -q "$tmp/$name.nupkg" runtimes/ios/native/onnxruntime.xcframework.zip -d "$tmp"
unzip -q "$tmp/runtimes/ios/native/onnxruntime.xcframework.zip" \
    'onnxruntime.xcframework/ios-arm64/*' -d "$tmp/x"
archive="$tmp/x/onnxruntime.xcframework/ios-arm64/onnxruntime.framework/onnxruntime"

# Only the two entry points are exported; the rest of the archive is
# stripped to what they reach.
mkdir -p "$dir"
xcrun --sdk iphoneos clang++ -dynamiclib -arch arm64 \
    -isysroot "$(xcrun --sdk iphoneos --show-sdk-path)" -miphoneos-version-min=15.1 \
    -Wl,-force_load,"$archive" -Wl,-dead_strip \
    -Wl,-exported_symbol,_OrtGetApiBase \
    -Wl,-exported_symbol,_OrtSessionOptionsAppendExecutionProvider_CoreML \
    -Wl,-install_name,@rpath/libonnxruntime.dylib \
    -framework Foundation -framework CoreML -framework Accelerate \
    -o "$dir/libonnxruntime.dylib"
