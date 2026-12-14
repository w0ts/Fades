#!/usr/bin/env bash
# Renders background.html to background.png and background@2x.png with headless
# Chrome. The fonts are in fonts/ beside it (SIL OFL).
set -euo pipefail
cd "$(dirname "$0")"

chrome="${CHROME:-/Applications/Google Chrome.app/Contents/MacOS/Google Chrome}"

for scale in 1 2; do
    out=background.png
    [[ $scale == 2 ]] && out=background@2x.png
    "$chrome" --headless --disable-gpu --hide-scrollbars --allow-file-access-from-files \
        --force-device-scale-factor=$scale --window-size=660,440 \
        --virtual-time-budget=2000 --screenshot="$PWD/$out" "file://$PWD/background.html" 2>/dev/null
    echo "wrote $out"
done
