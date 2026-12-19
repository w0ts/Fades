"""Clears the clearance errors KiCad's DRC still finds after routing, without moving anything:

- a via of a power net (PWR class, 0.15 mm) too close: drawn 0.4 mm (JLC's 0.3 mm hole with 0.05 annular ring);
- a track of a power net too close (to another net or to the board edge): narrowed in 0.05 mm steps (not under 0.2 mm) until it keeps 0.151 mm;
- a lone GND via (a stitching or pair-shield via: no track on it) still too close: removed.

Runs the DRC again after each pass (at most 4 passes), then refills.

  python drc_fix.py bridge.kicad_pcb          (KiCad's Python)
"""
import json
import os
import subprocess
import sys
import tempfile

import pcbnew

import astar

KC = "/opt/homebrew/bin/kicad-cli"
MM = pcbnew.FromMM
SMALL_VIA = 0.4
MIN_PWR_TRACK = 0.2


def clearance_items(path: str) -> list:
    """[[uuid, ...], ...] of every clearance / hole-clearance error in kicad-cli's DRC report"""
    with tempfile.TemporaryDirectory(dir=os.path.dirname(os.path.abspath(path))) as d:
        out = os.path.join(d, "drc.json")
        subprocess.run([KC, "pcb", "drc", "--format", "json", "--severity-error", "-o", out, path],
                       capture_output=True, check=False)
        rep = json.load(open(out))
    return [[i["uuid"] for i in v["items"]] for v in rep.get("violations", [])
            if v["type"] in ("clearance", "hole_clearance", "copper_edge_clearance")]


def dangling_items(path: str) -> list:
    """uuids of the tracks and vias KiCad's DRC calls dangling (a loose end, a via used on one layer only)"""
    with tempfile.TemporaryDirectory(dir=os.path.dirname(os.path.abspath(path))) as d:
        out = os.path.join(d, "drc.json")
        subprocess.run([KC, "pcb", "drc", "--format", "json", "--severity-all", "-o", out, path],
                       capture_output=True, check=False)
        rep = json.load(open(out))
    return [v["items"][0]["uuid"] for v in rep.get("violations", [])
            if v["type"] in ("track_dangling", "via_dangling")]


def drop_dangling(board, path: str) -> int:
    """removes dangling stubs and one-sided vias (left by necks taken out and rejoined), a few rounds; saves"""
    n = 0
    for _ in range(4):
        ids = set(dangling_items(path))
        gone = [t for t in board.GetTracks() if t.m_Uuid.AsString() in ids]
        if not gone:
            break
        for t in gone:
            board.Delete(t)
        n += len(gone)
        pcbnew.ZONE_FILLER(board).Fill(board.Zones())
        board.Save(path)
    return n


def is_power(net: str) -> bool:
    return astar.NET_CLR.get(net, 0.1) >= 0.15 and net != "GND"


def gnd_track_ends(board) -> set:
    ends = set()
    for t in list(board.GetTracks()):
        if t.GetClass() == "PCB_TRACK" and t.GetNetname() == "GND":
            ends.update({(t.GetStartX(), t.GetStartY()), (t.GetEndX(), t.GetEndY())})
    return ends


def lone_gnd_via(v, ends: set) -> bool:
    return v.GetNetname() == "GND" and (v.GetStartX(), v.GetStartY()) not in ends
    # (plain ints: after many shape calls this KiCad build hands VECTOR2I back as a bare pointer)


def clear_of_others(board, t, clr: float) -> bool:
    L, net = t.GetLayer(), t.GetNetname()
    shapes = [p.GetEffectiveShape(L) for f in board.GetFootprints() for p in f.Pads()
              if p.GetNetname() != net and p.IsOnLayer(L)]
    shapes += [o.GetEffectiveShape(L) for o in board.GetTracks() if o.GetNetname() != net and o.IsOnLayer(L)]
    me = t.GetEffectiveShape(L)
    return not any(s.Collide(me, MM(clr)) for s in shapes)


def inside_edge(board, t, gap: float = 0.301) -> bool:
    bb, tb = board.GetBoardEdgesBoundingBox(), t.GetBoundingBox()
    return (tb.GetLeft() - bb.GetLeft() >= MM(gap) and bb.GetRight() - tb.GetRight() >= MM(gap)
            and tb.GetTop() - bb.GetTop() >= MM(gap) and bb.GetBottom() - tb.GetBottom() >= MM(gap))


def narrow(board, t) -> bool:
    w = round(pcbnew.ToMM(t.GetWidth()) - 0.05, 3)
    while w >= MIN_PWR_TRACK - 1e-6:
        t.SetWidth(MM(w))
        if clear_of_others(board, t, 0.151) and inside_edge(board, t):
            return True
        w = round(w - 0.05, 3)
    return False


def fix_pass(board, groups: list) -> int:
    by_id = {t.m_Uuid.AsString(): t for t in board.GetTracks()}
    ends = gnd_track_ends(board)
    fixed = 0
    drop = {}
    for g in groups:
        keys = [u for u in g if u in by_id]
        items = [by_id[u] for u in keys]
        done = False
        for it in items:                          # (1) shrink a power via
            if it.GetClass() == "PCB_VIA" and is_power(it.GetNetname()) and \
                    it.GetWidth(pcbnew.F_Cu) > MM(SMALL_VIA) + 10:
                it.SetWidth(MM(SMALL_VIA))
                done = True
        if done:
            fixed += 1
            continue
        for it in items:                          # (2) narrow a power track
            if it.GetClass() == "PCB_TRACK" and is_power(it.GetNetname()) and narrow(board, it):
                done = True
                break
        if done:
            fixed += 1
            continue
        for u, it in zip(keys, items):            # (3) drop a lone GND via
            if u in drop:
                fixed += 1
                break
            if it.GetClass() == "PCB_VIA" and lone_gnd_via(it, ends):
                drop[u] = it                      # (deleted after the pass: a removed item breaks the
                #                                     Python wrappers still pointing at it)
                fixed += 1
                break
    for u in drop:
        by_id.pop(u, None)
    for it in drop.values():
        board.Delete(it)
    return fixed


def fix(board, path: str) -> int:
    """fixes what it can; saves to path after each pass; returns the clearance errors left"""
    left = 0
    for _ in range(4):
        groups = clearance_items(path)
        left = len(groups)
        if not groups or fix_pass(board, groups) == 0:
            break
        pcbnew.ZONE_FILLER(board).Fill(board.Zones())
        board.Save(path)
    return len(clearance_items(path)) if left else 0


def main():
    path = sys.argv[1]
    astar.load_clearances(os.path.splitext(path)[0] + ".kicad_pro")
    board = pcbnew.LoadBoard(path)
    print(f"clearance errors left: {fix(board, path)}")
    print(f"dangling items removed: {drop_dangling(board, path)}")


if __name__ == "__main__":
    main()
