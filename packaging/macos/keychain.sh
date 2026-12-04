#!/usr/bin/env bash
# Usage: packaging/macos/keychain.sh import | remove
#
# For release builds on a Mac runner: `import` puts the Developer ID
# certificate in a keychain of its own for this run and prints
# CODESIGN_KEYCHAIN=<path> for packaging/macos/sign.sh; `remove` takes that
# keychain out of the search list and deletes it.
#
# A runner started by launchd has no unlocked login keychain, hence a keychain
# that the run creates, unlocks and throws away. It goes in front of the user's
# search list while the run signs; `remove` must always follow (also when the
# run fails), or a later signature on the same Mac could pick that copy.
#
# import reads:
#   MACOS_CERTIFICATE_P12   the certificate and its private key, .p12 in base64
#   MACOS_CERTIFICATE_PWD   the .p12's password
#   KEYCHAIN_PASSWORD       optional: the throwaway keychain's password
#                           (default: a random one)
# Both commands use RUNNER_TEMP (default: a temporary directory) for the keychain.
set -euo pipefail

[[ $# -eq 1 ]] || { echo "usage: $0 import|remove" >&2; exit 1; }
dir="${RUNNER_TEMP:-${TMPDIR:-/tmp}}"
name="release-signing.keychain-db"
keychain="$dir/$name"

search_list() {
    /usr/bin/security list-keychains -d user | /usr/bin/sed -e 's/^[[:space:]]*"//' -e 's/"$//'
}

case "$1" in
    import)
        : "${MACOS_CERTIFICATE_P12:?is not set}" "${MACOS_CERTIFICATE_PWD:?is not set}"
        password="${KEYCHAIN_PASSWORD:-$(/usr/bin/openssl rand -hex 24)}"
        cert="$(mktemp "$dir/cert.XXXXXX")"
        trap 'rm -f "$cert"' EXIT
        printf '%s' "$MACOS_CERTIFICATE_P12" | /usr/bin/base64 --decode > "$cert"
        /usr/bin/security delete-keychain "$keychain" 2>/dev/null || true
        /usr/bin/security create-keychain -p "$password" "$keychain"
        /usr/bin/security set-keychain-settings -lut 21600 "$keychain"
        /usr/bin/security unlock-keychain -p "$password" "$keychain"
        /usr/bin/security import "$cert" -P "$MACOS_CERTIFICATE_PWD" -f pkcs12 -k "$keychain" \
            -T /usr/bin/codesign >/dev/null
        /usr/bin/security set-key-partition-list -S apple-tool:,apple:,codesign: -s \
            -k "$password" "$keychain" >/dev/null
        others=()
        while IFS= read -r k; do
            [[ "$k" == */"$name" ]] || others+=("$k")
        done < <(search_list)
        /usr/bin/security list-keychains -d user -s "$keychain" ${others[@]+"${others[@]}"}
        echo "CODESIGN_KEYCHAIN=$keychain"
        ;;
    remove)
        keep=()
        while IFS= read -r k; do
            [[ "$k" == */"$name" ]] || keep+=("$k")
        done < <(search_list)
        [[ ${#keep[@]} -gt 0 ]] || keep=("$HOME/Library/Keychains/login.keychain-db")
        /usr/bin/security list-keychains -d user -s "${keep[@]}"
        /usr/bin/security delete-keychain "$keychain" 2>/dev/null || true
        ;;
    *)
        echo "usage: $0 import|remove" >&2
        exit 1
        ;;
esac
