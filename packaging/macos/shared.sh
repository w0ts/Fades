#!/usr/bin/env bash
# Usage: packaging/macos/shared.sh <dir>
#
# Builds the Mac app's parts into <dir>: the program `Fades` and, in
# <dir>/Frameworks, the app's code as a library shared with the add-ons
# (crates/shared) with Rust's own library. Universal by default; ARCHS="arm64"
# builds one kind. PROFILE: the Cargo profile (default shared, the installers').
#
# The flags every part and every add-on must be built with are here. They have
# a target directory of their own, so everyday builds stay as they are.
set -euo pipefail

[[ $# -eq 1 ]] || { echo "usage: $0 <dir>" >&2; exit 1; }
out="$1"
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
profile="${PROFILE:-shared}"
export RUSTFLAGS="-C prefer-dynamic"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target/shared-library}"

programs=()
libraries=()
rm -rf "$out"
mkdir -p "$out/Frameworks"
for arch in ${ARCHS:-arm64 x86_64}; do
    case "$arch" in
        arm64) target=aarch64-apple-darwin ;;
        x86_64) target=x86_64-apple-darwin ;;
        *) echo "error: no such architecture: $arch" >&2; exit 1 ;;
    esac
    cargo build --manifest-path "$root/Cargo.toml" --locked --profile "$profile" \
        -p fades-shared --features program --target "$target"
    dir="$CARGO_TARGET_DIR/$target/$profile"
    [[ "$profile" == dev ]] && dir="$CARGO_TARGET_DIR/$target/debug"
    programs+=("$dir/Fades-shared")
    libraries+=("$dir/libfades_shared.dylib")
    # Rust names its library after each kind's own build.
    cp "$(rustc --print target-libdir --target "$target")"/libstd-*.dylib "$out/Frameworks/"
done
lipo -create "${programs[@]}" -output "$out/Fades"
lipo -create "${libraries[@]}" -output "$out/Frameworks/libfades_shared.dylib"
chmod -R u+w "$out"
"$here/names.sh" "$out/Fades" "$out/Frameworks/libfades_shared.dylib"
