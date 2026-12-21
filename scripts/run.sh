#!/bin/sh
# Builds Fades (release), signs it with the development certificate (a stable
# identity, so the firewall keeps its rule), asks a running development copy
# (Fades or Fades Plus, current or earlier name) to quit as the Dock does, and
# starts the new build. Used by `make run` (macOS).
#
# SIGN_IDENTITY: the codesign identity (default: the User's development certificate).
# JOBS: cargo jobs (default 6). FADES_NO_UPDATE_CHECK is set for the started copy.
cd "$(dirname "$0")/.." || exit 1
HERE=$(pwd)
IDENTITY="${SIGN_IDENTITY:-8125660B7AA3782DAB5E51997E4407E0FE73229C}"
JOBS="${JOBS:-6}"
BIN="$HERE/target/release/Fades"

# The Overbridge box code comes from the Wishes submodule.
git submodule update --init vendor/dn2-wishes || { echo "submodule fetch failed: nothing restarted"; exit 1; }
nice -n 19 cargo build --release -p fades-app --bin Fades -j "$JOBS" 2>&1 | grep -E "^(error|warning: unused)|Finished" | tee /dev/stderr | grep -q Finished || { echo "build failed: nothing restarted"; exit 1; }
# Run from a small app bundle: macOS only asks for (and then allows) local network
# access, which Link and Sync need, for an app that says why it wants it.
APP="$HERE/target/release/Fades.app"
mkdir -p "$APP/Contents/MacOS" || exit 1
# The packaged app's own descriptions, plus the keys that name this bundle.
PLIST="$APP/Contents/Info.plist"
cp "$HERE/packaging/macos/Info.plist" "$PLIST" || exit 1
for pair in CFBundleIdentifier=com.w0ts.fades.dev CFBundleName=Fades CFBundleExecutable=Fades CFBundlePackageType=APPL; do
  plutil -remove "${pair%%=*}" "$PLIST" 2>/dev/null
  plutil -insert "${pair%%=*}" -string "${pair#*=}" "$PLIST" || exit 1
done
plutil -remove NSHighResolutionCapable "$PLIST" 2>/dev/null
plutil -insert NSHighResolutionCapable -bool true "$PLIST" || exit 1
# The app icon, for the Finder and the Dock.
mkdir -p "$APP/Contents/Resources" || exit 1
cp "$HERE/crates/app/icon/fades.icns" "$APP/Contents/Resources/fades.icns" || exit 1
plutil -remove CFBundleIconFile "$PLIST" 2>/dev/null
plutil -insert CFBundleIconFile -string fades "$PLIST" || exit 1

for pid in $(pgrep -x Fades) $(pgrep -x Fades-Plus) $(pgrep -x Backspn) $(pgrep -x Backspn-Plus); do
  case "$(ps -o comm= -p "$pid")" in
    */target/release/Fades|*/target/release/Fades-Plus|*/target/release/Backspn|*/target/release/Backspn-Plus) ;;
    */target/release/Fades.app/Contents/MacOS/Fades|*/target/release/Fades-Plus.app/Contents/MacOS/Fades-Plus) ;;
    *) continue ;;
  esac
  # The normal macOS quit request (as from the Dock): the app closes cleanly.
  swift "$HERE/scripts/quit.swift" "$pid"
  for _ in $(seq 120); do
    kill -0 "$pid" 2>/dev/null || break
    sleep 0.5
  done
  # The new copy would only bring this one forward (one Fades per library).
  kill -0 "$pid" 2>/dev/null && { echo "the running copy ($pid) did not close: nothing restarted"; exit 1; }
done

ORT=$(ls "$HOME"/Library/Application\ Support/pyinstaller/bincache*/arm64/adhoc/no-entitlements/onnxruntime/capi/libonnxruntime.*.dylib 2>/dev/null | tail -1)
cp "$BIN" "$APP/Contents/MacOS/Fades" || exit 1
# The stems runtime goes inside the app, where it looks for it: stems work
# however the app is opened (Dock, Finder), not only from here.
if [ -n "$ORT" ]; then
  cp "$ORT" "$APP/Contents/MacOS/libonnxruntime.dylib" || exit 1
  codesign --force --sign "$IDENTITY" "$APP/Contents/MacOS/libonnxruntime.dylib" || exit 1
fi
codesign --force --sign "$IDENTITY" --identifier com.w0ts.fades.dev "$APP" || exit 1
: > "$HERE/target/live.log"
open -n --env FADES_NO_UPDATE_CHECK=1 --env ORT_DYLIB_PATH="$ORT" --stdout "$HERE/target/live.log" --stderr "$HERE/target/live.log" "$APP" || exit 1
sleep 2
pgrep -fl "Fades.app/Contents/MacOS"
echo "log: $HERE/target/live.log"
