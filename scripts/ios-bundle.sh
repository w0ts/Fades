#!/usr/bin/env bash
# Wraps a built iOS binary as an .app with its Info.plist (the two Files-app
# keys included: the app's Documents folder shows in the Files app).
#
#   scripts/ios-bundle.sh <binary> <App.app> <bundle id> <version> [store]
#
# "store" is for a binary built without the app's default features
# (FADES_IOS_VARIANT=store scripts/ios-device.sh): no accessory protocol, no
# accessory background mode, and no word of DVS, which that build leaves out.
set -euo pipefail

binary="${1:?binary}"
app="${2:?app}"
bundle_id="${3:?bundle id}"
version="${4:?version}"
variant="${5:-full}"

if [[ "$variant" == store ]]; then
    accessory=""
    background="<string>audio</string>"
    inputs="while a Live Input deck plays them or a recorder records them"
else
    accessory="<key>UISupportedExternalAccessoryProtocols</key>
  <array><string>com.native-instruments.traktordj.kontrols4mk2</string></array>"
    background="<string>audio</string><string>external-accessory</string>"
    inputs="while a Live Input deck plays them, a DVS deck follows a timecode record or a recorder records them"
fi

rm -rf "$app"
mkdir -p "$app"
cp "$binary" "$app/Fades"

# The ONNX Runtime stem separation loads (crates/separate/src/runtime.rs looks
# in Fades.app/Frameworks). Built once, kept in target/ios/onnxruntime. It is
# the device (arm64) library, so the simulator build (target ...-ios-sim) gets
# none and its stems report the missing library.
if [[ "$binary" != *-ios-sim/* ]]; then
    runtime="$(dirname "$0")/../target/ios/onnxruntime"
    if [[ ! -f "$runtime/libonnxruntime.dylib" ]]; then
        "$(dirname "$0")/../packaging/ios/onnxruntime.sh" "$runtime"
    fi
    mkdir -p "$app/Frameworks"
    cp "$runtime/libonnxruntime.dylib" "$app/Frameworks/"
fi

# The home-screen icon, from the app's own icon: iOS wants opaque full-bleed
# squares in the sizes below, so ios-icon.swift cuts off the artwork's
# transparent margin and fills its rounded corners (iOS rounds them itself).
icon="$(dirname "$0")/../crates/app/icon/fades-app.png"
flat="$(mktemp -t fades-icon).png"
swift "$(dirname "$0")/ios-icon.swift" "$icon" "$flat"
for size in "60x60@2x:120" "60x60@3x:180" "76x76@2x:152" "83.5x83.5@2x:167"; do
    sips -s format png -z "${size##*:}" "${size##*:}" "$flat" --out "$app/AppIcon${size%%:*}.png" >/dev/null
done
rm -f "$flat"

cat > "$app/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>$bundle_id</string>
  <key>CFBundleExecutable</key><string>Fades</string>
  <key>CFBundleName</key><string>Fades</string>
  <key>CFBundleDisplayName</key><string>Fades</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>MinimumOSVersion</key><string>14.0</string>
  <key>UIDeviceFamily</key><array><integer>1</integer><integer>2</integer></array>
  <key>UILaunchScreen</key><dict/>
  <key>UIRequiresFullScreen</key><true/>
  <!-- iPhone: locked to landscape with the Dynamic Island on the left (the
       home indicator on the right = UIInterfaceOrientationLandscapeRight; the
       right inset is the meter strip, see phone::island_side). iPad: all. -->
  <key>UISupportedInterfaceOrientations</key>
  <array>
    <string>UIInterfaceOrientationLandscapeRight</string>
  </array>
  <key>UISupportedInterfaceOrientations~ipad</key>
  <array>
    <string>UIInterfaceOrientationLandscapeLeft</string>
    <string>UIInterfaceOrientationLandscapeRight</string>
    <string>UIInterfaceOrientationPortrait</string>
    <string>UIInterfaceOrientationPortraitUpsideDown</string>
  </array>
  <key>CFBundleIcons</key>
  <dict><key>CFBundlePrimaryIcon</key>
    <dict><key>CFBundleIconFiles</key><array><string>AppIcon60x60</string></array></dict></dict>
  <key>CFBundleIcons~ipad</key>
  <dict><key>CFBundlePrimaryIcon</key>
    <dict><key>CFBundleIconFiles</key><array><string>AppIcon60x60</string><string>AppIcon76x76</string><string>AppIcon83.5x83.5</string></array></dict></dict>
  $accessory
  <!-- The music and the controller keep going with the screen off or another
       app in front: audio, and the controller's accessory link where the
       build has it. -->
  <key>UIBackgroundModes</key>
  <array>$background</array>
  <key>NSMicrophoneUsageDescription</key><string>Fades reads the audio inputs of a connected interface, such as a controller's line inputs, $inputs, and only then.</string>
  <key>NSCameraUsageDescription</key><string>Fades uses the camera only to read the QR code of your other device's ID when you add it to Fades Sync.</string>
  <key>NSLocalNetworkUsageDescription</key><string>Fades finds your other devices on the local network to sync your library with them, and the people nearby you share with.</string>
  <key>NSBonjourServices</key>
  <array><string>_fades-share._tcp</string><string>_fades-bep._tcp</string></array>
  <key>UIFileSharingEnabled</key><true/>
  <key>LSSupportsOpeningDocumentsInPlace</key><true/>
</dict>
</plist>
PLIST
