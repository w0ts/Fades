#!/usr/bin/env bash
# Usage: packaging/windows/shared.sh <dir>
#
# Builds the Windows app's parts into <dir>: the program `Fades.exe` and, beside
# it, the app's code as a DLL shared with the add-ons (crates/shared) with Rust's
# own DLL. PROFILE: the Cargo profile (default shared, the installers'); a debug
# build has more functions than a DLL can give out.
#
# The flags every part and every add-on must be built with are here. They have
# a target directory of their own, so everyday builds stay as they are.
set -euo pipefail

[[ $# -eq 1 ]] || { echo "usage: $0 <dir>" >&2; exit 1; }
out="$1"
root="$(cd "$(dirname "$0")/../.." && pwd)"
profile="${PROFILE:-shared}"
target=x86_64-pc-windows-msvc
export RUSTFLAGS="-C prefer-dynamic"
CARGO_TARGET_DIR="$(cygpath -m "${CARGO_TARGET_DIR:-$root/target/shared-library}")"
export CARGO_TARGET_DIR

cargo build --manifest-path "$(cygpath -m "$root/Cargo.toml")" --locked --profile "$profile" \
    -p fades-shared --features program --target "$target"
dir="$CARGO_TARGET_DIR/$target/$profile"
rm -rf "$out"
mkdir -p "$out"
cp "$dir/Fades-shared.exe" "$out/Fades.exe"
cp "$dir/fades_shared.dll" "$out/"
cp "$(cygpath -u "$(rustc --print target-libdir --target "$target")")"/std-*.dll "$out/"
ls -l "$out"
