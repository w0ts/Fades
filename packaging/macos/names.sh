#!/usr/bin/env bash
# Usage: packaging/macos/names.sh <file>...
#
# Makes programs and libraries look for libfades_shared.dylib where the app has
# it (its run path), not in the folder it was built in. Run it before signing.
set -euo pipefail

name=libfades_shared.dylib
for file in "$@"; do
    [[ "$(basename "$file")" == "$name" ]] && install_name_tool -id "@rpath/$name" "$file"
    while read -r built; do
        install_name_tool -change "$built" "@rpath/$name" "$file"
    done < <(otool -L "$file" | awk -v name="/$name" 'index($1, name) && $1 ~ /^\// && !/:$/ {print $1}' | sort -u)
    if otool -L "$file" | grep -E "^[[:space:]]+/.*/$name"; then
        echo "error: $file still names a build folder" >&2
        exit 1
    fi
done
