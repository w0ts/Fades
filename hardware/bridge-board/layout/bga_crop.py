"""Crops a part of a whole-board picture (kicad-cli svg, fit to the board): the RT1062 (14 x 14 mm round U1), or,
with net names, the box round those nets' tracks (+ 1 mm).

  python bga_crop.py bridge.kicad_pcb board.png out.png [NET ...]     (KiCad's Python; magick)
"""
import subprocess
import sys

import pcbnew


def main():
    board = pcbnew.LoadBoard(sys.argv[1])
    bb = board.GetBoardEdgesBoundingBox()
    left, top = pcbnew.ToMM(bb.GetLeft()), pcbnew.ToMM(bb.GetTop())
    w, h = pcbnew.ToMM(bb.GetWidth()), pcbnew.ToMM(bb.GetHeight())
    nets = set(sys.argv[4:])
    if nets:
        xs, ys = [], []
        for t in board.GetTracks():
            if t.GetNetname() in nets:
                for p in (t.GetStart(), t.GetEnd()):
                    xs.append(pcbnew.ToMM(p.x) - left)
                    ys.append(pcbnew.ToMM(p.y) - top)
        x0, x1, y0, y1 = min(xs) - 1, max(xs) + 1, min(ys) - 1, max(ys) + 1
    else:
        p = board.FindFootprintByReference("U1").GetPosition()
        cx, cy = pcbnew.ToMM(p.x) - left, pcbnew.ToMM(p.y) - top
        x0, x1, y0, y1 = cx - 7, cx + 7, cy - 7, cy + 7
    size = subprocess.run(["magick", "identify", "-format", "%w %h", sys.argv[2]], capture_output=True, text=True).stdout
    pw, ph = (int(v) for v in size.split())
    sx, sy = pw / w, ph / h
    x0, y0 = max(x0, 0), max(y0, 0)
    subprocess.run(["magick", sys.argv[2], "-crop", f"{int((x1 - x0) * sx)}x{int((y1 - y0) * sy)}+{int(x0 * sx)}+{int(y0 * sy)}",
                    "+repage", sys.argv[3]], check=True)
    print("saved", sys.argv[3])


if __name__ == "__main__":
    main()
