#!/bin/sh
# Freerouting 2.5.0 (github.com/freerouting/freerouting, GPL-3.0) into scratch/fr/, SHA-256 checked (as jank's).
set -eu
cd "$(dirname "$0")"
J=scratch/fr/freerouting-2.5.0.jar
SUM=f6f51bb02245e8e717f9359bd260cc9c5c0b1bc0acc8b7cb2cd5b8ffeb5de3c7
mkdir -p scratch/fr
[ -f "$J" ] || curl -fsSL -o "$J" https://github.com/freerouting/freerouting/releases/download/v2.5.0/freerouting-2.5.0.jar
echo "$SUM  $J" | shasum -a 256 -c -
