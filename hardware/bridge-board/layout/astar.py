"""A small grid A* router on L1 / L4 for the bridge board (KiCad's Python), used by pairs.py, power.py and
finish.py. 0.05 mm grid; a track centre keeps (its half width + the other net's class clearance, at least 0.1 mm)
from other copper, (half width + 0.2 mm) from holes, 0.3 mm + half width from the board edge (JLC multilayer rules).
"""
import heapq
import json

import pcbnew

G = 0.05
CLR = 0.1
HOLE = 0.2
EDGE = 0.3
VIA_D, VIA_DRILL = 0.45, 0.3
LAYERS = (pcbnew.F_Cu, pcbnew.B_Cu)
STEPS = [(1, 0, 1.0), (-1, 0, 1.0), (0, 1, 1.0), (0, -1, 1.0),
         (1, 1, 1.414), (1, -1, 1.414), (-1, 1, 1.414), (-1, -1, 1.414)]
NET_CLR = {}


def MM(v):
    return pcbnew.FromMM(v)


def mm(v):
    return pcbnew.ToMM(v)


def load_clearances(pro):
    """net -> its net class clearance (mm), from the project file"""
    d = json.load(open(pro))["net_settings"]
    cls = {c["name"]: c["clearance"] for c in d["classes"]}
    NET_CLR.update({n: max([cls.get(c, CLR) for c in cs] or [CLR])
                    for n, cs in (d.get("netclass_assignments") or {}).items()})


def obstacles(board, nets, L, clr=CLR):
    """{clearance: [shapes]}: the copper on layer L of every net not in `nets`; the clearance is the larger of
    `clr` (the routed net's own class) and the other net's class clearance"""
    out = {}
    for it in [p for f in board.GetFootprints() for p in f.Pads()] + list(board.GetTracks()):
        if it.IsOnLayer(L) and it.GetNetname() not in nets:
            c = max(clr, NET_CLR.get(it.GetNetname(), CLR))
            out.setdefault(c, []).append(it.GetEffectiveShape(L))
    return out


def holes(board):
    hs = [(p.GetEffectiveHoleShape(), p.GetNetname()) for f in board.GetFootprints() for p in f.Pads() if p.HasHole()]
    hs += [(t.GetEffectiveHoleShape(), t.GetNetname()) for t in board.GetTracks() if t.GetClass() == "PCB_VIA"]
    return hs


class Grid:
    """free cells for a track of width `width` of the nets `nets` (several for a pair routed as one fat track)
    around the box of a and b (+ margin); vias only when `vias`"""

    def __init__(self, board, nets, a, b, width, margin=4.0, layers=LAYERS, vias=True, keep=(), clr=CLR):
        self.layers, self.width, self.allow_via = layers, width, vias
        edge = board.GetBoardEdgesBoundingBox()
        e = EDGE + width / 2
        self.x0 = max(min(a[0], b[0]) - margin, mm(edge.GetLeft()) + e)
        self.y0 = max(min(a[1], b[1]) - margin, mm(edge.GetTop()) + e)
        x1 = min(max(a[0], b[0]) + margin, mm(edge.GetRight()) - e)
        y1 = min(max(a[1], b[1]) + margin, mm(edge.GetBottom()) - e)
        self.nx, self.ny = int((x1 - self.x0) / G) + 1, int((y1 - self.y0) / G) + 1
        obs = {L: obstacles(board, nets, L, clr) for L in layers}
        other_holes = [h for h, n in holes(board) if n not in nets]
        self.blocked = {L: self.raster_by(obs[L], width / 2) | self.raster(other_holes, HOLE + width / 2)
                        | self.raster(list(keep), width / 2 + CLR) for L in layers}
        self.near = {L: self.raster_by(obs[L], width / 2 + 0.3) for L in layers}
        self.via = set()
        if vias:
            for L in LAYERS:
                o = obstacles(board, nets, L, clr)
                self.via |= self.raster_by(o, VIA_D / 2)
                self.via |= self.raster([s for v in o.values() for s in v], HOLE + VIA_DRILL / 2)
            self.via |= self.raster([h for h, _ in holes(board)], 0.25 + VIA_DRILL / 2)

    def xy(self, i, j):
        return self.x0 + i * G, self.y0 + j * G

    def cell(self, x, y):
        return int(round((x - self.x0) / G)), int(round((y - self.y0) / G))

    def raster_by(self, groups, extra):
        out = set()
        for c, shapes in groups.items():
            out |= self.raster(shapes, c + extra)
        return out

    def raster(self, shapes, clr):
        out = set()
        c = MM(clr)
        for s in shapes:
            bb = s.BBox()
            i0, j0 = self.cell(mm(bb.GetLeft()) - clr, mm(bb.GetTop()) - clr)
            i1, j1 = self.cell(mm(bb.GetRight()) + clr, mm(bb.GetBottom()) + clr)
            for i in range(max(i0, 0), min(i1, self.nx - 1) + 1):
                for j in range(max(j0, 0), min(j1, self.ny - 1) + 1):
                    x, y = self.xy(i, j)
                    if s.Collide(pcbnew.VECTOR2I(MM(x), MM(y)), c):
                        out.add((i, j))
        return out

    def route(self, a, b, relax=4, hug=0.0, via_cost=30.0, turn_cost=0.0, first=None):
        """cells from a to b ([(i, j, layer index)]) or None; `relax` cells round each end ignore obstacles
        (they sit on the net's own pad); turn_cost makes straight runs cheaper (a 90 degree turn costs three
        times a 45 degree one); turns sharper than 90 degrees are never taken; `first`: the heading at a, as an
        index in STEPS"""
        s, g = self.cell(*a) + (0, -1 if first is None else first), self.cell(*b) + (0,)
        h = lambda n: ((n[0] - g[0]) ** 2 + (n[1] - g[1]) ** 2) ** 0.5
        start = s
        openq, came, cost = [(h(start), start)], {start: None}, {start: 0.0}
        goal = None
        while openq:
            _, n = heapq.heappop(openq)
            if n[:3] == g:
                goal = n
                break
            i, j, k, d = n
            nxt = []
            for di, (si, sj, c) in enumerate(STEPS):
                m = (i + si, j + sj, k)
                if not (0 <= m[0] < self.nx and 0 <= m[1] < self.ny):
                    continue
                free = (m[0], m[1]) not in self.blocked[self.layers[k]]
                if free or abs(m[0] - g[0]) + abs(m[1] - g[1]) < relax or abs(m[0] - s[0]) + abs(m[1] - s[1]) < relax:
                    if d != -1:
                        dot = STEPS[d][0] * si + STEPS[d][1] * sj
                        if dot < 0:
                            continue
                        turn = 0.0 if di == d else (turn_cost if dot > 0 else 3 * turn_cost)
                    else:
                        turn = 0.0
                    nxt.append((m + (di,), c + turn))
            if self.allow_via and len(self.layers) > 1 and (i, j) not in self.via:
                nxt.append(((i, j, 1 - k, d), via_cost))
            for m, c in nxt:
                nc = cost[n] + c + (hug if (m[0], m[1]) in self.near[self.layers[m[2]]] else 0.0)
                if nc < cost.get(m, 1e18):
                    cost[m], came[m] = nc, n
                    heapq.heappush(openq, (nc + h(m), m))
        if goal is None:
            return None
        path, n = [], goal
        while n is not None:
            path.append(n[:3])
            n = came[n]
        return path[::-1]

    def corners(self, path, a, b):
        """[(x, y, layer index)]: the path's turning points (and layer changes), ends snapped to a / b"""
        pts = [path[0]]
        for p, q in zip(path[1:], path[2:] + [None]):
            if q is None or p[2] != pts[-1][2] or q[2] != p[2] or \
                    (p[0] - pts[-1][0]) * (q[1] - p[1]) != (p[1] - pts[-1][1]) * (q[0] - p[0]):
                pts.append(p)
        out = [self.xy(i, j) + (k,) for i, j, k in pts]
        out[0] = (a[0], a[1], out[0][2])
        out[-1] = (b[0], b[1], out[-1][2])
        return out


def track(board, net, a, b, width, layer=pcbnew.F_Cu):
    t = pcbnew.PCB_TRACK(board)
    t.SetStart(pcbnew.VECTOR2I(MM(a[0]), MM(a[1])))
    t.SetEnd(pcbnew.VECTOR2I(MM(b[0]), MM(b[1])))
    t.SetWidth(MM(width))
    t.SetLayer(layer)
    t.SetNet(board.FindNet(net))
    board.Add(t)
    return t


def via(board, net, p, d=VIA_D, drill=VIA_DRILL):
    v = pcbnew.PCB_VIA(board)
    v.SetPosition(pcbnew.VECTOR2I(MM(p[0]), MM(p[1])))
    v.SetWidth(MM(d))
    v.SetDrill(MM(drill))
    v.SetNet(board.FindNet(net))
    board.Add(v)
    return v


def lay(board, net, pts, width):
    """tracks along corners() points, a via at each layer change; returns the items added"""
    items = []
    for p, q in zip(pts, pts[1:]):
        if p[2] != q[2]:
            items.append(via(board, net, q[:2]))
        elif p[:2] != q[:2]:
            items.append(track(board, net, p[:2], q[:2], width, LAYERS[p[2]]))
    return items
