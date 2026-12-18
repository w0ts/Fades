#!/usr/bin/env bash
# Usage: packaging/windows/installer.sh
#
# Builds the Windows installer in target/packages: the program and its shared
# libraries (shared.sh), packed by cargo-packager with the product's settings in
# crates/app/Cargo.toml, and what runtime.sh put in target/runtime.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
PARTS="$(cygpath -m "$root/target/windows-app")"
export PARTS
"$here/shared.sh" "$PARTS"

# The same settings, with the program that is built already and its libraries.
# shellcheck disable=SC2016 # PowerShell's own variables.
config="$(cargo metadata --manifest-path "$(cygpath -m "$root/Cargo.toml")" --no-deps --format-version 1 |
    powershell.exe -NoProfile -NonInteractive -Command '
        $ErrorActionPreference = "Stop"
        $app = ([Console]::In.ReadToEnd() | ConvertFrom-Json).packages | Where-Object name -eq "fades-app"
        $config = $app.metadata.packager
        $config.PSObject.Properties.Remove("before-packaging-command")
        $config."binaries-dir" = $env:PARTS
        $config.resources += "$env:PARTS/*.dll"
        $config | Add-Member version $app.version
        $config | ConvertTo-Json -Depth 9 -Compress')"
cd "$root/crates/app"
cargo packager --config "$config" --formats nsis
