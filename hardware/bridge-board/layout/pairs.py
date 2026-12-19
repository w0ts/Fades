"""The two USB 2.0 high-speed pairs, drawn before Freerouting (KiCad's Python, called by route.py).

Each pair runs on L1 over L2's solid GND, coupled, no via: from the fan-out's stub ends under the RT1062 (fanout4.py)
down, sideways through its ESD chip (flow-through: the track runs from pad to pad under the chip) and down into
the USB-C socket. The socket's two rows are joined beside the pads: D- behind them (B7 to A7), D+ in front of them,
under the socket body (A6 to B6); the pair lands on A7 (D-) and B6 (D+).

Geometry, 90 ohm differential on JLC's JLC04161H-7628 stack-up (L1 over a 0.2104 mm 7628 prepreg, Dk 4.4, 1 oz
outer copper): 0.24 mm tracks, 0.15 mm apart (IPC-2141A edge-coupled microstrip: Z0 = 61.8 ohm, Zdiff = 93.7 ohm
without solder mask; the mask takes it down a few ohm). The pair is routed as one fat track (both tracks + their
gap + 0.2 mm each side kept free for the length-matching bumps) by astar.py, then split into its two tracks. The
shorter track of a pair gets 90 degree bumps on its outer side until both are within 0.05 mm of each other.
"""
import math

import pcbnew

import astar

W = 0.24              # pair track width
GAP = 0.15
D = (W + GAP) / 2     # centre line to each track
RESERVE = 0.2         # room each side for the bumps (their height)
NECK = 0.1            # from the stub ends to the pair, and at the ESD pads
JOINT = 0.2           # the socket's row joints
BUMP_W, BUMP_S = 0.4, 0.4
MATCH = 0.05

# chip-local mm: fan-out stub ends (y 5.4, fanout4.STUB) and the pair's start (heading down)
PAIRS = [
    dict(dp="HOST_DP", dn="HOST_DN", dp_stub=(-0.325, 5.4), dn_stub=(-0.65, 5.4), port=(-0.4875, 6.1),
         esd="U6", conn="J3", way=-1),
    dict(dp="DEV_DP", dn="DEV_DN", dp_stub=(1.3, 5.4), dn_stub=(0.0, 5.4), port=(0.65, 6.9),
         esd="U3", conn="J1", way=1),
]
HIGH_CAP_VIA = (0.65, 5.9)    # P8 (VDD_HIGH_CAP) leaves between the two device tracks: its via, before they meet


def MM(v):
    return pcbnew.FromMM(v)


def mm(v):
    return pcbnew.ToMM(v)


def pad_xy(board, ref, num):
    p = [q for q in board.FindFootprintByReference(ref).Pads() if q.GetNumber() == num][0]
    return mm(p.GetPosition().x), mm(p.GetPosition().y), mm(p.GetSize().y)


def unit(a, b):
    dx, dy = b[0] - a[0], b[1] - a[1]
    L = math.hypot(dx, dy)
    return dx / L, dy / L


def clean(pts):
    out = [pts[0]]
    for p in pts[1:]:
        if math.hypot(p[0] - out[-1][0], p[1] - out[-1][1]) > 1e-6:
            out.append(p)
    keep = [out[0]]
    for p, q in zip(out[1:], out[2:] + [None]):
        if q is None:
            keep.append(p)
            continue
        u, v = unit(keep[-1], p), unit(p, q)
        if abs(u[0] * v[1] - u[1] * v[0]) > 1e-6 or u[0] * v[0] + u[1] * v[1] < 0:
            keep.append(p)
    return keep


def offset(pts, d):
    """the polyline moved by d along its left normal (screen axes: heading (1, 0) -> left is (0, -1)), mitred"""
    n = []
    for a, b in zip(pts, pts[1:]):
        u = unit(a, b)
        n.append((u[1], -u[0]))
    out = [(pts[0][0] + d * n[0][0], pts[0][1] + d * n[0][1])]
    for k in range(1, len(pts) - 1):
        a, b = n[k - 1], n[k]
        f = d / (1 + a[0] * b[0] + a[1] * b[1])
        out.append((pts[k][0] + f * (a[0] + b[0]), pts[k][1] + f * (a[1] + b[1])))
    out.append((pts[-1][0] + d * n[-1][0], pts[-1][1] + d * n[-1][1]))
    return out


def length(pts):
    return sum(math.hypot(b[0] - a[0], b[1] - a[1]) for a, b in zip(pts, pts[1:]))


def fat_route(board, nets, a0, a1, b1, b0):
    """centre line a0 -> a1 (fixed lead-in) -> A* -> b1 -> b0 (fixed lead-out)"""
    width = 2 * D + W + 2 * RESERVE
    g = astar.Grid(board, nets, a1, b1, width, margin=5.0, layers=(pcbnew.F_Cu,), vias=False)
    h = unit(a0, a1)
    first = [k for k, s in enumerate(astar.STEPS) if abs(s[0] / math.hypot(s[0], s[1]) - h[0]) < 1e-3
             and abs(s[1] / math.hypot(s[0], s[1]) - h[1]) < 1e-3]
    p = g.route(a1, b1, relax=2, turn_cost=3.0, first=first[0] if first else None)
    if p is None:
        return None
    mid = [c[:2] for c in g.corners(p, a1, b1)]
    return clean([a0] + mid + [b0])


def bumps(pts, need, side):
    """pts with 90 degree bumps (height <= RESERVE, outward: side +1 = left), on its straight runs from the
    longest down, until they add `need` mm; returns (points, mm added)"""
    per = 2 * RESERVE
    plan = {}
    left = need
    for i in sorted(range(len(pts) - 1), key=lambda i: -length(pts[i:i + 2])):
        if left <= 1e-6:
            break
        fit = int((length(pts[i:i + 2]) - BUMP_S) // (BUMP_W + BUMP_S))
        k = min(fit, math.ceil(left / per))
        if k <= 0:
            continue
        hs = [RESERVE] * k
        hs[-1] = min(RESERVE, (left - per * (k - 1)) / 2)
        plan[i] = hs
        left -= sum(2 * h for h in hs)
    out = [pts[0]]
    for i in range(len(pts) - 1):
        a, b = pts[i], pts[i + 1]
        if i in plan:
            u = unit(a, b)
            n = (side * u[1], -side * u[0])
            k = len(plan[i])
            t = (length([a, b]) - (k * (BUMP_W + BUMP_S) - BUMP_S)) / 2
            for h in plan[i]:
                p0 = (a[0] + u[0] * t, a[1] + u[1] * t)
                p3 = (p0[0] + u[0] * BUMP_W, p0[1] + u[1] * BUMP_W)
                out += [p0, (p0[0] + n[0] * h, p0[1] + n[1] * h), (p3[0] + n[0] * h, p3[1] + n[1] * h), p3]
                t += BUMP_W + BUMP_S
        out.append(b)
    return out, need - max(left, 0.0)


def draw(board, net, pts, width):
    return [astar.track(board, net, a, b, width) for a, b in zip(pts, pts[1:])]


def stub_length(board, net, cx, cy):
    """the fan-out's track length of `net` inside the ball array (to its stub end)"""
    return sum(t.GetLength() for t in board.GetTracks() if t.GetClass() == "PCB_TRACK" and t.GetNetname() == net
               and abs(mm(t.GetStart().x) - cx) < 6 and abs(mm(t.GetStart().y) - cy) < 6) / 1e6


def route_pair(board, pr, cx, cy):
    """draws one pair; returns (centre line points, {net: length}) or raises"""
    loc = lambda p: (cx + p[0], cy + p[1])
    way = pr["way"]
    esd, conn = pr["esd"], pr["conn"]
    pins = {n: sorted([(mm(q.GetPosition().x), mm(q.GetPosition().y)) for q in
                       board.FindFootprintByReference(esd).Pads() if q.GetNetname() == n], key=lambda p: way * p[0])
            for n in (pr["dp"], pr["dn"])}
    uy = sum(p[1] for n in pins for p in pins[n]) / 4
    ent_x, ext_x = pins[pr["dp"]][0][0], pins[pr["dp"]][1][0]
    s0 = loc(pr["port"])
    s1 = (s0[0], s0[1] + 0.5)
    # at the ESD chip the two tracks part at 45 degrees to the pads' rows and enter each pad straight, from beyond
    # its outer end (pads 1.32 mm long): clear of the middle pads (GND, VBUS)
    pitch = abs(pins[pr["dp"]][0][1] - pins[pr["dn"]][0][1]) / 2
    straight = 1.15
    reach = straight + (pitch - D)
    e0, e1 = (ent_x - way * reach, uy), (ent_x - way * (reach + 0.6), uy)
    f0, f1 = (ext_x + way * reach, uy), (ext_x + way * (reach + 0.6), uy)
    a7, b6 = pad_xy(board, conn, "A7"), pad_xy(board, conn, "B6")
    a6, b7 = pad_xy(board, conn, "A6"), pad_xy(board, conn, "B7")
    back = a7[1] - a7[2] / 2
    front = a7[1] + a7[2] / 2
    k0 = ((a7[0] + b6[0]) / 2, back - 0.5)
    k1 = (k0[0], back - 1.2)
    nets = {pr["dp"], pr["dn"]}
    c1 = fat_route(board, nets, s0, s1, e1, e0)
    if c1 is None:
        raise RuntimeError(f"{pr['dp']}: no way from the chip to {esd}")
    lines1 = {pr["dp"]: offset(c1, D), pr["dn"]: offset(c1, -D)}
    c2 = fat_route(board, nets, f0, f1, k1, k0)
    if c2 is None:
        raise RuntimeError(f"{pr['dp']}: no way from {esd} to {conn}")
    lines2 = {pr["dp"]: offset(c2, D), pr["dn"]: offset(c2, -D)}
    stubs = {pr["dp"]: loc(pr["dp_stub"]), pr["dn"]: loc(pr["dn_stub"])}
    land = {pr["dp"]: b6, pr["dn"]: a7}
    extra = {}
    for n in nets:
        ins, outs = pins[n]
        knee_in = (ins[0] - way * straight, ins[1])
        knee_out = (outs[0] + way * straight, outs[1])
        necks = [[stubs[n], lines1[n][0]], [lines1[n][-1], knee_in, ins], [outs, knee_out, lines2[n][0]],
                 [lines2[n][-1], (land[n][0], back)]]
        extra[n] = (stub_length(board, n, cx, cy) + sum(length(x) for x in necks) + length([ins, outs]))
        for x in necks:
            draw(board, n, x, NECK if x is necks[0] else W)
        draw(board, n, [ins, outs], W)            # (under the ESD chip, pad to pad)
    lens = {n: extra[n] + length(lines1[n]) + length(lines2[n]) for n in nets}
    short = min(lens, key=lens.get)
    need = abs(lens[pr["dp"]] - lens[pr["dn"]])
    side = 1 if short == pr["dp"] else -1         # (outward: away from the partner)
    if need > MATCH:                              # (the bumps near the chip first, where the difference comes from)
        lines1[short], got = bumps(lines1[short], need, side)
        if need - got > MATCH:
            lines2[short], _ = bumps(lines2[short], need - got, side)
        lens[short] = extra[short] + length(lines1[short]) + length(lines2[short])
    for n in nets:
        draw(board, n, lines1[n], W)
        draw(board, n, lines2[n], W)
    # the socket's rows: D- joined behind the pads (B7 - A7), D+ in front, under the socket body (A6 - B6)
    jb, jf = back - 0.3, front + 0.3
    draw(board, pr["dn"], [(b7[0], back), (b7[0], jb), (a7[0], jb), (a7[0], back)], JOINT)
    draw(board, pr["dp"], [(a6[0], front), (a6[0], jf), (b6[0], jf), (b6[0], front)], JOINT)
    return c1 + c2, lens


def high_cap_via(board, cx, cy):
    """VDD_HIGH_CAP (P8): its stub end on to a via between the two pairs; C12 joins it on L4"""
    end = (cx + HIGH_CAP_VIA[0], cy + 5.4)
    v = (cx + HIGH_CAP_VIA[0], cy + HIGH_CAP_VIA[1])
    astar.track(board, "VDD_HIGH_CAP", end, v, 0.2)
    astar.via(board, "VDD_HIGH_CAP", v, 0.4, 0.3)


def gnd_vias(board, centre_lines, step=1.5):
    """GND vias (0.45 / 0.3) along both sides of each pair, where they keep JLC's clearances (and the other
    net's class clearance: 0.15 mm from the PWR nets)"""
    others = {L: [(it.GetEffectiveShape(L), max(0.1, astar.NET_CLR.get(it.GetNetname(), 0.1)))
                  for it in [p for f in board.GetFootprints() for p in f.Pads()]
                  + list(board.GetTracks()) if it.IsOnLayer(L) and it.GetNetname() != "GND"]
              for L in (pcbnew.F_Cu, pcbnew.B_Cu)}
    hl = [p.GetEffectiveHoleShape() for f in board.GetFootprints() for p in f.Pads() if p.HasHole()]
    hl += [t.GetEffectiveHoleShape() for t in board.GetTracks() if t.GetClass() == "PCB_VIA"]
    edge = board.GetBoardEdgesBoundingBox()
    count = 0
    for pts in centre_lines:
        for a, b in zip(pts, pts[1:]):
            L = length([a, b])
            u = unit(a, b)
            n = (u[1], -u[0])
            t = 0.5
            while t < L - 0.3:
                for s in (1, -1):
                    for off in (0.75, 0.9, 1.05):
                        p = (a[0] + u[0] * t + s * n[0] * off, a[1] + u[1] * t + s * n[1] * off)
                        c = pcbnew.VECTOR2I(MM(p[0]), MM(p[1]))
                        if not edge.Contains(c) or min(abs(p[0] - mm(edge.GetLeft())), abs(p[0] - mm(edge.GetRight())),
                                                       abs(p[1] - mm(edge.GetTop())), abs(p[1] - mm(edge.GetBottom()))) < 0.6:
                            continue
                        pad = pcbnew.SHAPE_CIRCLE(c, MM(0.225))
                        hole = pcbnew.SHAPE_CIRCLE(c, MM(0.15))
                        if any(o.Collide(pad, MM(c)) or o.Collide(hole, MM(0.2)) for L in others for o, c in others[L]):
                            continue
                        if any(h.Collide(hole, MM(0.25)) for h in hl):
                            continue
                        v = astar.via(board, "GND", p)
                        hl.append(v.GetEffectiveHoleShape())
                        count += 1
                        break
                t += step
    return count


def route_pairs(board):
    """both pairs + the P8 via + GND vias; prints the lengths; returns the items' count"""
    u1 = board.FindFootprintByReference("U1")
    cx, cy = mm(u1.GetPosition().x), mm(u1.GetPosition().y)
    high_cap_via(board, cx, cy)
    lines = []
    for pr in PAIRS:
        c, lens = route_pair(board, pr, cx, cy)
        lines.append(c)
        print(f"pair {pr['dp']}/{pr['dn']}: " + ", ".join(f"{n} {v:.3f} mm" for n, v in sorted(lens.items()))
              + f", difference {abs(lens[pr['dp']] - lens[pr['dn']]):.3f} mm", flush=True)
    return lines
