#!/bin/sh
# Builds the bridge box firmware for the Teensy 4.1 with plain compiler calls: the board's core
# (from teensy/toolchain, see setup.sh), our copy of the USB host library (vendor/USBHost_t36),
# the box's common code and the sketch. Out: teensy/build/bridge.hex.
#
# Usage: teensy/build.sh
#   TEENSY_PACKAGE: the board package folder (default: teensy/toolchain/data/packages/teensy).
#   JOBS: compiler jobs at once (default 4).
#   RELEASE=1: without the development safety net (phone.cpp: BRIDGE_DEV_SAFETY).
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
package=${TEENSY_PACKAGE:-"$here/toolchain/data/packages/teensy"}
core="$package/hardware/avr/1.62.0/cores/teensy4"
libs="$package/hardware/avr/1.62.0/libraries"
bin=$(ls -d "$package"/tools/teensy-compile/*/arm/bin 2>/dev/null | tail -1)
[ -d "$core" ] && [ -n "$bin" ] || { echo "no Teensy package at $package: run teensy/setup.sh" >&2; exit 1; }
out="$here/build"
jobs=${JOBS:-4}

cpu="-mthumb -mcpu=cortex-m7 -mfloat-abi=hard -mfpu=fpv5-d16"
defs="-D__IMXRT1062__ -DARDUINO_TEENSY41 -DF_CPU=600000000 -DTEENSYDUINO=160 -DARDUINO=10607 -DLAYOUT_US_ENGLISH -DUSB_DISABLED"
if [ -n "${RELEASE:-}" ]; then defs="$defs -DBRIDGE_RELEASE"; else defs="$defs -DBRIDGE_DEV_SAFETY"; fi
incs="-I$core -I$root/vendor/USBHost_t36 -I$root/common -I$here/tunnel_teensy -I$libs/SdFat/src -I$libs/SPI"
common="-O2 -g -Wall -ffunction-sections -fdata-sections -nostdlib -MMD $cpu $defs $incs"
cflags="$common"
cxxflags="$common -std=gnu++17 -fno-exceptions -fpermissive -fno-rtti -fno-threadsafe-statics -felide-constructors -Wno-error=narrowing -Wno-psabi"

mkdir -p "$out/obj/core" "$out/obj/host" "$out/obj/box"
list="$out/compile.txt"
: > "$list"
add() { # source, object folder
  obj="$2/$(basename "$1").o"
  case "$1" in
    *.c) echo "$bin/arm-none-eabi-gcc $cflags -c $1 -o $obj" ;;
    *.cpp|*.ino) echo "$bin/arm-none-eabi-g++ $cxxflags -x c++ -c $1 -o $obj" ;;
    *.S) echo "$bin/arm-none-eabi-gcc $common -x assembler-with-cpp -c $1 -o $obj" ;;
  esac >> "$list"
}
# The core's yield() serves its serial ports, which a build without its USB does not have: the
# sketch has its own (main.cpp).
for f in "$core"/*.c "$core"/*.cpp "$core"/*.S; do
  case "$f" in */yield.cpp) continue ;; esac
  [ -f "$f" ] && add "$f" "$out/obj/core"
done
for f in "$root"/vendor/USBHost_t36/*.cpp; do add "$f" "$out/obj/host"; done
for f in "$root"/common/*.c "$here"/tunnel_teensy/*.c "$here"/tunnel_teensy/*.cpp "$here"/tunnel_teensy/*.ino; do
  [ -f "$f" ] && add "$f" "$out/obj/box"
done
# One line per compile; a failed one stops the build.
tr '\n' '\0' < "$list" | xargs -0 -P "$jobs" -n 1 sh -c 'eval "$0" || exit 255'

rm -f "$out/core.a"
"$bin/arm-none-eabi-gcc-ar" rcs "$out/core.a" "$out"/obj/core/*.o
"$bin/arm-none-eabi-gcc" -O2 -Wl,--gc-sections,--relax,--no-warn-rwx-segments -T"$core/imxrt1062_t41.ld" $cpu \
  -o "$out/bridge.elf" "$out"/obj/host/*.o "$out"/obj/box/*.o "$out/core.a" \
  -L"$core" -larm_cortexM7lfsp_math -lm -lstdc++
"$bin/arm-none-eabi-objcopy" -O ihex -R .eeprom "$out/bridge.elf" "$out/bridge.hex"
"$bin/arm-none-eabi-size" "$out/bridge.elf"
echo "built: $out/bridge.hex"
