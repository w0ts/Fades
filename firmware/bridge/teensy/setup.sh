#!/bin/sh
# Fetches what the firmware build needs into teensy/toolchain/ (not in git): the Teensy board
# package (compiler and core, Teensyduino 1.62), through the arduino-cli inside Arduino IDE 2 on
# macOS or the one on the PATH. Nothing is installed elsewhere.
#
# Usage: teensy/setup.sh
set -eu

here=$(cd "$(dirname "$0")" && pwd)
dir="$here/toolchain"
cli=${ARDUINO_CLI:-"/Applications/Arduino IDE.app/Contents/Resources/app/lib/backend/resources/arduino-cli"}
[ -x "$cli" ] || cli=arduino-cli

mkdir -p "$dir"
cat > "$dir/arduino-cli.yaml" <<EOF
board_manager:
  additional_urls:
    - https://www.pjrc.com/teensy/package_teensy_index.json
directories:
  data: $dir/data
  downloads: $dir/downloads
  user: $dir/user
EOF
"$cli" --config-file "$dir/arduino-cli.yaml" core update-index
"$cli" --config-file "$dir/arduino-cli.yaml" core install teensy:avr@1.62.0
echo "ready: $dir"
