"""Joins the connections Freerouting leaves open: asks KiCad's DRC for the unconnected items, then routes each
with astar.py (0.15 mm track, 0.45 / 0.3 mm vias on L1 / L4; 0.1 mm when 0.15 finds no way). Refills the zones.

  python finish.py bridge.kicad_pcb          (KiCad's Python; kicad-cli on the PATH or in /opt/homebrew/bin)
"""
import json
import os
import subprocess
import sys
import tempfile

import pcbnew

import astar

KC = "/opt/homebrew/bin/kicad-cli"
GRID_SLACK = 0.03          # (the 0.05 mm grid's corners come up to ~0.02 mm closer than the clearance asked)


def unconnected(path):
    """[(net, (x, y), (x, y))] in board mm, from kicad-cli's DRC report (json)"""
    with tempfile.TemporaryDirectory(dir=os.path.dirname(os.path.abspath(path))) as d:
        out = os.path.join(d, "drc.json")
        subprocess.run([KC, "pcb", "drc", "--format", "json", "-o", out, path], capture_output=True)
        rep = json.load(open(out))
    pairs = []
    for u in rep.get("unconnected_items", []):
        it = u["items"]
        if len(it) < 2:
            continue
        net = it[0]["description"].split("[")[1].split("]")[0] if "[" in it[0]["description"] else ""
        pairs.append((net, (it[0]["pos"]["x"], it[0]["pos"]["y"]), (it[1]["pos"]["x"], it[1]["pos"]["y"])))
    return pairs


def join(board, net, a, b):
    own = astar.NET_CLR.get(net, astar.CLR)
    # last try for a signal net: JLC's 0.09 mm track and gap (+0.01 for the grid)
    tries = [(0.15, own + GRID_SLACK), (0.1, own + GRID_SLACK)] + ([(0.09, 0.1)] if own < 0.15 else [])
    for w, clr in tries:
        g = astar.Grid(board, {net}, a, b, w, margin=5.0, clr=clr)
        p = g.route(a, b, turn_cost=0.2)
        if p:
            return astar.lay(board, net, g.corners(p, a, b), w)
    return None


def on_copper(board, net, p, L):
    """is point p (mm) on copper of `net` on layer L"""
    v = pcbnew.VECTOR2I(astar.MM(p[0]), astar.MM(p[1]))
    return any(it.GetNetname() == net and it.IsOnLayer(L) and it.GetEffectiveShape(L).Collide(v, 0)
               for it in [q for f in board.GetFootprints() for q in f.Pads()] + list(board.GetTracks()))


def straight(board, net, a, b):
    """a straight track between a and b where both lie on the net's copper on one outer layer and it keeps the
    clearances (JLC's 0.09 mm for a 0.09 mm signal track; 0.2 mm from other nets' holes): the A* grid cannot
    always reach two points that sit off its 0.05 mm cells between the RT1062's vias"""
    own = astar.NET_CLR.get(net, astar.CLR)
    for L in astar.LAYERS:
        if not (on_copper(board, net, a, L) and on_copper(board, net, b, L)):
            continue
        obs = astar.obstacles(board, {net}, L, own)
        hl = [h for h, n in astar.holes(board) if n != net]
        for w in (0.15, 0.1) + ((0.09,) if own < 0.15 else ()):
            t = astar.track(board, net, a, b, w, L)
            me = t.GetEffectiveShape(L)
            gap = {c: (0.09 if w < 0.1 and c < 0.15 else c) for c in obs}
            if not any(o.Collide(me, astar.MM(gap[c] + 0.005)) for c, os_ in obs.items() for o in os_) and \
                    not any(h.Collide(me, astar.MM(0.2)) for h in hl):
                return [t]
            board.Delete(t)
    return None


def finish(board, path):
    """routes every open connection of the saved board at `path` into `board`; returns the nets left open"""
    left = []
    for net, a, b in unconnected(path):
        items = join(board, net, a, b) or straight(board, net, a, b)
        print(f"  finish {net}: {'no way' if items is None else len(items)}", flush=True)
        if items is None:
            left.append(net)
    return left


def main():
    path = sys.argv[1]
    astar.load_clearances(os.path.splitext(path)[0] + ".kicad_pro")
    board = pcbnew.LoadBoard(path)
    left = finish(board, path)
    pcbnew.ZONE_FILLER(board).Fill(board.Zones())
    board.Save(path)
    print("left open:", left or "none")


if __name__ == "__main__":
    main()
