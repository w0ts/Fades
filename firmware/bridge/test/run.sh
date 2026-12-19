#!/bin/sh
# Builds and runs the host tests of the box's common code.
# Usage: test/run.sh [vectors file]   (default: crates/control/src/tunnel/vectors.txt)
#        test/run.sh --gen            (prints the vectors from this codec)
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
out="$root/build-test"
mkdir -p "$out"

cc -std=c11 -Wall -Wextra -Werror -O1 -g -fsanitize=address,undefined \
  -I"$root/common" -I"$here" \
  "$root/common/tunnel_codec.c" "$root/common/usbmidi.c" "$root/common/usb_walk.c" \
  "$root/common/hid_desc.c" "$root/common/box.c" "$root/common/usbdesc.c" "$root/common/audio.c" \
  "$here/test_main.c" "$here/test_vectors.c" "$here/test_codec.c" "$here/test_box.c" "$here/test_usbdesc.c" "$here/test_audio.c" \
  -o "$out/tunnel-test"

if [ "${1:-}" = "--gen" ]; then
  exec "$out/tunnel-test" --gen
fi

vectors=${1:-"$root/../../crates/control/src/tunnel/vectors.txt"}
exec "$out/tunnel-test" ${vectors:+"$vectors"}
