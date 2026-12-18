#!/usr/bin/env bash
# Usage: packaging/macos/app.sh
#
# Builds target/packages/Fades.app, not signed yet: the program and its shared
# library (shared.sh), packed by cargo-packager with the product's settings in
# crates/app/Cargo.toml, and the stem separation runtime. ARCHS as in shared.sh.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
parts="$root/target/mac-app"
"$here/shared.sh" "$parts"

# The same settings, with the program that is built already.
config="$(cargo metadata --manifest-path "$root/Cargo.toml" --no-deps --format-version 1 |
    jq -c --arg dir "$parts" '.packages[] | select(.name == "fades-app") | .version as $version
        | .metadata.packager | del(."before-packaging-command")
        | . + {version: $version, "binaries-dir": $dir}')"
product="$(jq -r '."product-name"' <<<"$config")"
app="$root/target/packages/$product.app"
rm -rf "$app"
(cd "$root/crates/app" && cargo packager --config "$config" --formats app)
mkdir -p "$app/Contents/Frameworks"
cp "$parts/Frameworks/"*.dylib "$app/Contents/Frameworks/"
"$here/onnxruntime.sh" "$app/Contents/Frameworks"
echo "$app"
