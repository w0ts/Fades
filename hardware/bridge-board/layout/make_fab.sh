#!/bin/sh
# Bridge board, 4 layers: DRC, Gerbers + drill zipped for JLCPCB, BOM, CPL, pictures (after jank's make_fab.sh).
#   sh layout/make_fab.sh          (KiCad 10: kicad-cli and its Python; rsvg-convert, magick; the board routed by route.py)
set -eu
cd "$(dirname "$0")"
KC=/opt/homebrew/bin/kicad-cli
KP=/Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/3.9/bin/python3.9
Q() { grep -v "wxApp\|stdpbase\|Fontconfig" || true; }
mkdir -p fab pictures
T=$(mktemp -d "$PWD/fab/tmp.XXXX")
"$KC" pcb drc --severity-all --schematic-parity -o fab/drc.rpt bridge.kicad_pcb 2>&1 | Q >/dev/null || true
grep -E "Found" fab/drc.rpt || true
grep -E "^\[" fab/drc.rpt | sed 's/\].*/]/' | sort | uniq -c || true
rm -f fab/bridge-gerbers.zip && mkdir -p "$T/gerbers"
"$KC" pcb export gerbers --layers F.Cu,In1.Cu,In2.Cu,B.Cu,F.Mask,B.Mask,F.Paste,B.Paste,F.Silkscreen,B.Silkscreen,Edge.Cuts \
    --no-protel-ext --use-drill-file-origin -o "$T/gerbers/" bridge.kicad_pcb 2>&1 | Q >/dev/null
"$KC" pcb export drill --format excellon --excellon-separate-th --drill-origin plot -o "$T/gerbers/" bridge.kicad_pcb 2>&1 | Q >/dev/null
(cd "$T/gerbers" && zip -q -r ../../bridge-gerbers.zip .)
python3 make_bom.py ../bridge-parts-priced.csv fab/bridge-bom.csv
"$KP" make_cpl.py bridge.kicad_pcb fab/bridge-cpl.csv 2>&1 | Q
"$KC" pcb render --side top --width 1600 --height 1300 --quality high --zoom 0.95 -o pictures/render-top.png bridge.kicad_pcb 2>&1 | Q >/dev/null
"$KC" pcb render --side bottom --width 1600 --height 1300 --quality high --zoom 0.95 -o pictures/render-bottom.png bridge.kicad_pcb 2>&1 | Q >/dev/null
for L in F.Cu:L1-top In1.Cu:L2-gnd In2.Cu:L3-3v3 B.Cu:L4-bottom; do
    layer=${L%%:*}; name=${L#*:}
    mirror=""; [ "$layer" = B.Cu ] && mirror="--mirror"
    "$KC" pcb export svg --layers "$layer,Edge.Cuts" --mode-single --fit-page-to-board --exclude-drawing-sheet $mirror \
        -o "$T/$name.svg" bridge.kicad_pcb 2>&1 | Q >/dev/null
    rsvg-convert -w 2000 -b white "$T/$name.svg" -o "pictures/$name.png"
done
"$KC" pcb export svg --layers F.Cu,Edge.Cuts --mode-single --fit-page-to-board --exclude-drawing-sheet \
    -o "$T/bga.svg" bridge.kicad_pcb 2>&1 | Q >/dev/null
rsvg-convert -w 4000 -b white "$T/bga.svg" -o "$T/bga.png"
"$KP" bga_crop.py bridge.kicad_pcb "$T/bga.png" pictures/bga-closeup.png 2>&1 | Q
"$KC" pcb export svg --layers F.Cu,F.Fab,Edge.Cuts --mode-single --fit-page-to-board --exclude-drawing-sheet \
    -o "$T/usb.svg" bridge.kicad_pcb 2>&1 | Q >/dev/null
rsvg-convert -w 4000 -b white "$T/usb.svg" -o "$T/usb.png"
"$KP" bga_crop.py bridge.kicad_pcb "$T/usb.png" pictures/usb-host-pair.png HOST_DP HOST_DN 2>&1 | Q
"$KP" bga_crop.py bridge.kicad_pcb "$T/usb.png" pictures/usb-ipad-pair.png DEV_DP DEV_DN 2>&1 | Q
rm -rf "$T"
echo "fab/bridge-gerbers.zip fab/bridge-bom.csv fab/bridge-cpl.csv pictures/*.png"
