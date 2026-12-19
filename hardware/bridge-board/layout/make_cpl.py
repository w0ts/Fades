"""fab/bridge-cpl.csv from the routed board: every part's origin (mm, from the board's lower left, y up, as JLC
wants) and rotation. KiCad's library footprints are not JLC's: ROT_FIX adds the turn JLC's own models need, as
listed by the community kicad-jlcpcb-tools rotation table (an assumption per package, to check in JLC's
placement preview before ordering, the BGA and the QFNs first).

  python make_cpl.py bridge.kicad_pcb fab/bridge-cpl.csv     (KiCad's Python)
"""
import re
import sys

import pcbnew

ROT_FIX = [                       # (footprint name regex, degrees added)
    (r"^SOT-223", 180), (r"^SOT-23", 180), (r"^SOIC-", 270), (r"^WQFN-", 270),
    (r"^USB_C_Receptacle_HRO_TYPE-C-31-M-12", 180), (r"^D_SMA", 180), (r"^D_SOD-323", 0),
    (r"^LFBGA-", 0), (r"^Crystal_SMD_3225", 0), (r"^L_Bourns_SRP7028A", 0), (r"^SW_Push_1P1T_XKB_TS-1187A", 0),
]
SKIP = ("TP",)                    # test points: bare pads, not placed


def nat(ref):
    m = re.match(r"([A-Z]+)(\d+)", ref)
    return (m.group(1), int(m.group(2))) if m else (ref, 0)


def main():
    board = pcbnew.LoadBoard(sys.argv[1])
    bb = board.GetBoardEdgesBoundingBox()
    ox, oy = pcbnew.ToMM(bb.GetLeft()), pcbnew.ToMM(bb.GetBottom())
    rows = []
    for f in board.GetFootprints():
        ref = f.GetReference()
        if ref.startswith(SKIP):
            continue
        name = f.GetFPID().GetLibItemName().wx_str() if hasattr(f.GetFPID().GetLibItemName(), "wx_str") else str(f.GetFPID().GetLibItemName())
        fix = next((d for rx, d in ROT_FIX if re.search(rx, name)), 0)
        rot = (round(f.GetOrientationDegrees()) + fix) % 360
        p = f.GetPosition()
        rows.append((ref, pcbnew.ToMM(p.x) - ox, oy - pcbnew.ToMM(p.y), rot))
    with open(sys.argv[2], "w") as fh:
        fh.write("Designator,Mid X,Mid Y,Layer,Rotation\n")
        for ref, x, y, rot in sorted(rows, key=lambda r: nat(r[0])):
            fh.write(f"{ref},{x:.3f}mm,{y:.3f}mm,Top,{rot}\n")
    print(f"{len(rows)} parts -> {sys.argv[2]}")


if __name__ == "__main__":
    main()
