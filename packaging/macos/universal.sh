#!/usr/bin/env bash
# Usage: packaging/macos/universal.sh <App.app>
#
# Turns the Apple Silicon app built by cargo-packager into a universal one: adds
# the Intel build of the binary and the stem separation runtime. Run it before
# signing. Needs `rustup target add x86_64-apple-darwin`.
#
# It builds the bundle's CFBundleExecutable, as a binary of the workspace
# CARGO_MANIFEST (default this repo's Cargo.toml), into CARGO_TARGET_DIR
# (default the workspace's target directory), with the Cargo profile
# BUILD_PROFILE (default dist, the installers' profile, as the packager's
# before-packaging-command).
set -euo pipefail

[[ $# -eq 1 ]] || { echo "usage: $0 <app>" >&2; exit 1; }
app="${1%/}"
here="$(cd "$(dirname "$0")" && pwd)"
manifest="${CARGO_MANIFEST:-$here/../../Cargo.toml}"
target_dir="${CARGO_TARGET_DIR:-$(cd "$(dirname "$manifest")" && pwd)/target}"
profile="${BUILD_PROFILE:-dist}"
name="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$app/Contents/Info.plist")"

cargo build --profile "$profile" --bin "$name" --target x86_64-apple-darwin --manifest-path "$manifest"

bin="$app/Contents/MacOS/$name"
lipo -create "$bin" "$target_dir/x86_64-apple-darwin/$profile/$name" -output "$bin.universal"
mv "$bin.universal" "$bin"
for arch in arm64 x86_64; do lipo "$bin" -verify_arch "$arch"; done

"$here/onnxruntime.sh" "$app/Contents/Frameworks"
