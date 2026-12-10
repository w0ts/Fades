#!/usr/bin/env bash
# Builds Fades for the iOS simulator, wraps it as an .app and installs it on
# a simulator (booted headless). `--launch` also opens the Simulator app and
# starts Fades, which puts a window on the screen.
#
#   scripts/ios-sim.sh "iPad Pro 11-inch (M5)"            build and install
#   scripts/ios-sim.sh "iPhone 17" --launch               and start it
#
# Cargo has to be rustup's (the Homebrew one has no iOS standard library), and
# the simulator target's bindgen needs a triple clang accepts.
set -euo pipefail
cd "$(dirname "$0")/.."

device="${1:?usage: scripts/ios-sim.sh \"<simulator name>\" [--launch]}"
launch="${2:-}"
target=aarch64-apple-ios-sim
bundle_id=io.github.w0ts.fades

toolchain="$(rustup which cargo)"
toolchain="$(dirname "$toolchain")"
export PATH="$toolchain:$PATH" RUSTC="$toolchain/rustc"
# The Opus C code needs ___chkstk_darwin, which libSystem has from iOS 13; the
# Rust target's own default is older, and the link fails without this.
export IPHONEOS_DEPLOYMENT_TARGET=14.0
sdk="$(xcrun --sdk iphonesimulator --show-sdk-path)"
export BINDGEN_EXTRA_CLANG_ARGS_aarch64_apple_ios_sim="--target=arm64-apple-ios14.0-simulator -isysroot $sdk"

# STOPGAP: iOS 27 stops any app built against its SDK that does not use the
# UIScene life cycle (EXC_BREAKPOINT in UIKit at launch), and winit 0.30, which
# eframe 0.37 is on, starts apps the old way. Linking with an iOS 26 SDK stamp
# keeps the old behaviour. To remove once winit adopts scenes.
cargo rustc -p fades-app --bin Fades --target "$target" -- -C link-arg=-Wl,-platform_version,ios-simulator,14.0,26.0

app="target/ios/Fades.app"
version="$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="fades-app"))')"
scripts/ios-bundle.sh "target/$target/debug/Fades" "$app" "$bundle_id" "$version"

# Booting is headless: no window until `--launch` opens the Simulator app.
xcrun simctl boot "$device" 2>/dev/null || true
xcrun simctl install "$device" "$app"
echo "installed $bundle_id on $device"
if [[ "$launch" == "--launch" ]]; then
    open -a Simulator
    xcrun simctl launch --terminate-running-process "$device" "$bundle_id"
fi
