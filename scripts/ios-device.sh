#!/usr/bin/env bash
# Builds Fades for a real iPhone or iPad, signs it and installs it.
#
#   scripts/ios-device.sh "My iPad"            build, sign, install
#   scripts/ios-device.sh "My iPad" --launch   and start it (unlock the device first)
#   scripts/ios-device.sh "My iPad" --build    build and sign only (for ios-publish.sh)
#
# The device has to be paired (Xcode > Window > Devices and Simulators) and in
# Developer Mode. The signing profile is the newest wildcard one in Xcode's
# profile folder that lists the device; its certificate is the identity in the
# keychain that the profile names. Nothing is written into the repo.
set -euo pipefail
cd "$(dirname "$0")/.."

name="${1:?usage: scripts/ios-device.sh \"<device name>\" [--launch|--build]}"
launch="${2:-}"
target=aarch64-apple-ios
bundle_id=io.github.w0ts.fades
here="$PWD"

toolchain="$(dirname "$(rustup which cargo)")"
export PATH="$toolchain:$PATH" RUSTC="$toolchain/rustc"
# The Opus C code needs ___chkstk_darwin, which libSystem has from iOS 13; the
# Rust target's own default is older, and the link fails without this.
export IPHONEOS_DEPLOYMENT_TARGET=14.0
sdk="$(xcrun --sdk iphoneos --show-sdk-path)"
export BINDGEN_EXTRA_CLANG_ARGS_aarch64_apple_ios="--target=arm64-apple-ios14.0 -isysroot $sdk"

mkdir -p target # not there yet in a fresh checkout
work="$(mktemp -d "$here/target/ios-device.XXXXXX")"
trap 'rm -rf "$work"' EXIT

xcrun devicectl list devices --json-output "$work/devices.json" >/dev/null 2>&1
udid="$(python3 - "$work/devices.json" "$name" <<'PY'
import json, sys
devices = json.load(open(sys.argv[1]))["result"]["devices"]
found = [d for d in devices if d["deviceProperties"]["name"] == sys.argv[2]
         and d["hardwareProperties"].get("reality") != "simulated"]
if not found:
    sys.exit(f"no paired device named {sys.argv[2]!r}")
print(found[0]["hardwareProperties"]["udid"])
PY
)"

# STOPGAP: iOS 27 stops any app built against its SDK that does not use the
# UIScene life cycle (EXC_BREAKPOINT in UIKit at launch), and winit 0.30, which
# eframe 0.37 is on, starts apps the old way. Linking with an iOS 26 SDK stamp
# keeps the old behaviour. To remove once winit adopts scenes.
# An optimised build: the unoptimised one cannot decode, draw the waveforms and
# play at once on the device (audio overruns, waveforms late or missing).
# FADES_IOS_PROFILE=dist builds with fat LTO and one code generation unit (the
# installers' profile: about 2-3 % less audio CPU, a clean build about twice as
# long); everyday installs keep the release profile.
profile="${FADES_IOS_PROFILE:-release}"
# FADES_IOS_VARIANT=store builds without the app's default features: no DVS,
# no Fine keylock engine, no controller over the system's accessory sessions.
variant="${FADES_IOS_VARIANT:-full}"
features=()
[[ "$variant" == store ]] && features=(--no-default-features)
cargo rustc --profile "$profile" -p fades-app --bin Fades --target "$target" ${features[@]+"${features[@]}"} -- -C link-arg=-Wl,-platform_version,ios,14.0,26.0
version="$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="fades-app"))')"
app="target/ios/Fades-device.app"
scripts/ios-bundle.sh "target/$target/$profile/Fades" "$app" "$bundle_id" "$version" "$variant"

# The wildcard profile that lists the device, and the identity it names.
profiles="$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles"
python3 - "$profiles" "$udid" "$work" <<'PY'
import glob, hashlib, plistlib, subprocess, sys
folder, udid, work = sys.argv[1:4]
best = None
for path in glob.glob(folder + "/*.mobileprovision"):
    raw = subprocess.run(["security", "cms", "-D", "-i", path], capture_output=True).stdout
    if not raw:
        continue
    p = plistlib.loads(raw)
    app_id = p["Entitlements"].get("application-identifier", "")
    if app_id.endswith(".*") and udid in (p.get("ProvisionedDevices") or []):
        if best is None or p["ExpirationDate"] > best[1]["ExpirationDate"]:
            best = (path, p)
if best is None:
    sys.exit("no wildcard provisioning profile lists this device")
path, p = best
team = p["Entitlements"]["application-identifier"].split(".")[0]
shas = {hashlib.sha1(c).hexdigest().upper() for c in p["DeveloperCertificates"]}
ids = subprocess.run(["security", "find-identity", "-v", "-p", "codesigning"],
                     capture_output=True, text=True).stdout
identity = next((l.split()[1] for l in ids.splitlines() if len(l.split()) > 1 and l.split()[1] in shas), None)
if identity is None:
    sys.exit("the profile's certificate is not in the keychain")
open(work + "/profile", "w").write(path)
open(work + "/team", "w").write(team)
open(work + "/identity", "w").write(identity)
PY
cp "$(cat "$work/profile")" "$app/embedded.mobileprovision"
team="$(cat "$work/team")"
cat > "$work/entitlements.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>application-identifier</key><string>$team.$bundle_id</string>
  <key>com.apple.developer.team-identifier</key><string>$team</string>
  <key>get-task-allow</key><true/>
</dict>
</plist>
PLIST
# The embedded library is signed first, with the same identity; the app's own
# signature then seals it. CODESIGN_KEYCHAIN names the keychain holding the
# identity, as for packaging/macos/sign.sh (default: the search list).
from=()
[[ -n "${CODESIGN_KEYCHAIN:-}" ]] && from=(--keychain "$CODESIGN_KEYCHAIN")
codesign --force ${from[@]+"${from[@]}"} --sign "$(cat "$work/identity")" "$app/Frameworks/libonnxruntime.dylib"
codesign --force ${from[@]+"${from[@]}"} --sign "$(cat "$work/identity")" --entitlements "$work/entitlements.plist" "$app"

if [[ "$launch" == "--build" ]]; then
    echo "built and signed $app for $name"
    exit 0
fi
xcrun devicectl device install app --device "$udid" "$app"
echo "installed $bundle_id on $name"
if [[ "$launch" == "--launch" ]]; then
    xcrun devicectl device process launch --device "$udid" --terminate-existing "$bundle_id"
fi
