#!/usr/bin/env bash
# Publishes the signed iOS app that scripts/ios-device.sh built as a page you
# open in Safari on the device to install it.
#
#   scripts/ios-publish.sh            publish target/ios/Fades-device.app
#   scripts/ios-publish.sh <App.app>  publish another signed bundle
#
# Where it goes is read from ~/.config/fades/ota.env (never from the repo):
#   OTA_SSH=<ssh alias or user@host of the web server>
#   OTA_DIR=<folder on that server that the web server publishes>
#   OTA_URL=<https address of that folder, no trailing slash>
#   OTA_DEVICE=<paired device the release workflow builds for>
# The folder name should be unguessable: the app carries its provisioning
# profile (team and device identifiers), so the page is unlisted, not private.
#
# Only devices that the bundle's provisioning profile lists can install it.
# Safari's install link needs HTTPS and Developer Mode on the device.
set -euo pipefail
cd "$(dirname "$0")/.."

config="$HOME/.config/fades/ota.env"
[ -f "$config" ] || { echo "missing $config (OTA_SSH, OTA_DIR, OTA_URL)" >&2; exit 1; }
# shellcheck source=/dev/null
. "$config"
: "${OTA_SSH:?}" "${OTA_DIR:?}" "${OTA_URL:?}"

app="${1:-target/ios/Fades-device.app}"
[ -d "$app" ] || { echo "no bundle at $app (run scripts/ios-device.sh first)" >&2; exit 1; }
bundle_id="$(plutil -extract CFBundleIdentifier raw "$app/Info.plist")"
version="$(plutil -extract CFBundleShortVersionString raw "$app/Info.plist")"
stamp="$(date -u +%Y%m%d-%H%M%S)"
built="$(date -u '+%Y-%m-%d %H:%M UTC')"
ipa="Fades-$version-$stamp.ipa"

work="$(mktemp -d "$PWD/target/ios-publish.XXXXXX")"
trap 'rm -rf "$work"' EXIT

mkdir "$work/Payload"
ditto "$app" "$work/Payload/Fades.app"
(cd "$work" && zip -qry "$ipa" Payload)

cat >"$work/manifest.xml" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>items</key><array><dict>
<key>assets</key><array><dict><key>kind</key><string>software-package</string><key>url</key><string>$OTA_URL/$ipa</string></dict></array>
<key>metadata</key><dict><key>bundle-identifier</key><string>$bundle_id</string><key>bundle-version</key><string>$version</string><key>kind</key><string>software</string><key>title</key><string>Fades</string></dict>
</dict></array></dict></plist>
EOF

cat >"$work/index.html" <<EOF
<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="robots" content="noindex, nofollow">
<title>Fades for iPhone and iPad</title>
<style>body{font:17px -apple-system,system-ui,sans-serif;max-width:32rem;margin:3rem auto;padding:0 1.2rem;line-height:1.45}
a.go{display:inline-block;margin:1rem 0;padding:.8rem 1.4rem;border-radius:.6rem;background:#0a84ff;color:#fff;text-decoration:none;font-weight:600}
small{color:#666}</style></head><body>
<h1>Fades</h1>
<p>Version $version, built $built.</p>
<p><a class="go" href="itms-services://?action=download-manifest&amp;url=$OTA_URL/manifest.xml">Install on this device</a></p>
<p><small>Open this page in Safari on the iPhone or iPad. It installs only on devices registered for this build, and Developer Mode must be on (Settings, Privacy &amp; Security). The first time, trust the developer under Settings, General, VPN &amp; Device Management.</small></p>
</body></html>
EOF

ssh -o BatchMode=yes "$OTA_SSH" "mkdir -p '$OTA_DIR'"
scp -q "$work/$ipa" "$work/manifest.xml" "$work/index.html" "$OTA_SSH:$OTA_DIR/"
# Readable by the web server; keep the newest three builds.
ssh -o BatchMode=yes "$OTA_SSH" "cd '$OTA_DIR' && chmod 755 . && chmod 644 *.ipa manifest.xml index.html && ls -1t Fades-*.ipa | tail -n +4 | xargs -r rm -f"
echo "published $ipa"
echo "page: $OTA_URL/"
