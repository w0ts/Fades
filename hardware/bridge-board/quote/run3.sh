#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# JLC Economic assembly quotes in a visible Chrome (never saved to the cart, never paid): RT1062 x5, RT1052 x5,
# RT1052 x10; the last window stays open. Needs playwright next to these scripts (npm install playwright, or a
# node_modules link to jank's scripts/jlcone/node_modules). Screenshots land in the current folder.
here=$(cd "$(dirname "$0")" && pwd); fab="$here/../layout/fab"
node "$here/jlcone_pcba.mjs" "$fab/bridge-gerbers.zip" "$fab/bridge-bom.csv" "$fab/bridge-cpl.csv" q1062x5 top 5 5
node "$here/jlcone_pcba.mjs" "$fab/bridge-gerbers.zip" "$here/bridge-bom-1052.csv" "$fab/bridge-cpl.csv" q1052x5 top 5 5
KEEP=1 node "$here/jlcone_pcba.mjs" "$fab/bridge-gerbers.zip" "$here/bridge-bom-1052.csv" "$fab/bridge-cpl.csv" q1052x10 top 10 10
