#!/usr/bin/env bash
# Usage: packaging/macos/dmg/make-dmg.sh <App.app> <out.dmg>
#
# Builds the drag-to-Applications disk image, named after the app. dmgbuild
# writes the window's layout (settings.py) straight into the image: no Finder
# window opens. Not create-dmg: it has Finder save the layout, and Finder on
# macOS 27.3 leaves out the background. Needs Python 3.11 or later.
set -euo pipefail

[[ $# -eq 2 ]] || { echo "usage: $0 <app> <out.dmg>" >&2; exit 1; }
app="${1%/}"
out="$2"
here="$(cd "$(dirname "$0")" && pwd)"
python3 -c 'import sys; sys.exit(sys.version_info < (3, 11))' \
    || { echo "error: the disk image needs Python 3.11 or later" >&2; exit 1; }

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# One TIFF holding both resolutions, so Retina screens get the @2x image.
tiffutil -cathidpicheck "$here/background.png" "$here/background@2x.png" -out "$tmp/background.tiff" >/dev/null
python3 -m venv "$tmp/venv"
"$tmp/venv/bin/pip" install --quiet --disable-pip-version-check --require-hashes -r "$here/requirements.txt"
rm -f "$out"
"$tmp/venv/bin/dmgbuild" -s "$here/settings.py" -D "app=$app" \
    -D "icon=$here/../../../crates/app/icon/fades.icns" -D "background=$tmp/background.tiff" \
    "$(basename "$app" .app)" "$out"
