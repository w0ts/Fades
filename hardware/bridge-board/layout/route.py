"""Routes the placed bridge board (make_board.py) on 4 layers with Freerouting 2.5.0 (fetch_freerouting.sh), after
jank's hardware/chip/freeroute.py:
  - the BGA fan-out drawn first (fanout4.py: USB pairs and outer signals on L1, dog-bone vias for the rest)
  - L2 (In1) one GND plane, L3 (In2) +3V3 round a VDD_SOC island (make_board.SOC_ISLAND); Freerouting sees both as
    planes (power layers: it routes on L1 and L4 only) and drops a via to them
  - net classes: BGA (nets with a ball: 0.1 mm, 0.1 mm clearance), USB (the two pairs: 0.25 mm), PWR (5 V and USB
    power, 0.4 mm, widened after), the rest 0.2 mm / 0.12 mm; new vias 0.5 / 0.3 mm
  - JLC's via hole to track 0.2 mm: in the DSN every via is drawn 0.5 mm wide for the clearance (0.25 + 0.1 =
    0.15 + 0.2), so Freerouting keeps it; the drawn 0.4 mm BGA vias stay 0.4 mm on the board
  - after the rounds: tracks widened where the clearance allows, GND pours on L1 and L4, stitching, island vias

  python route.py bridge.kicad_pcb        (KiCad's Python; java; the board is rewritten in place)
"""
import json
import os
import re
import subprocess
import sys

import pcbnew

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import astar
import fanout4
import drc_fix
import finish
import pairs
import power
import make_board
from stitch import stitch            # (jank's hardware/pcb/lib/stitch.py, after m-card's, CC0-1.0)

JAR = os.path.join(HERE, "scratch", "fr", "freerouting-2.5.0.jar")
KICAD_CLI = "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli"
MM = pcbnew.FromMM
OX = OY = 100.0
ROUNDS = int(os.environ.get("ROUNDS", "3"))
PASSES = os.environ.get("PASSES", "100")
THREADS = os.environ.get("THREADS", "2")
PWR = ["+5V", "VIN_SYS", "BUCK_SW", "VBUS_IN", "VBUS_DEV", "P1_VBUS", "IPAD_S"]
USB = ["DEV_DP", "DEV_DN", "HOST_DP", "HOST_DN"]
VBUS_POUR = [(33.55, 30.7), (36.0, 30.7), (40.0, 33.6), (40.0, 35.3), (38.0, 35.3), (33.55, 33.0)]   # board mm
PLANES = ["GND", "+3V3", "VDD_SOC"]           # (every pad of these gets its own via to its plane; not routed)
WIDE = {"+3V3": 0.4, "VDD_SOC": 0.4, "DCDC_LP": 0.5, "GND": 0.4, "+5V": 1.0, "VIN_SYS": 1.0, "BUCK_SW": 1.0,
        "VBUS_IN": 1.0, "VBUS_DEV": 1.0, "IPAD_S": 1.0, "P1_VBUS": 0.8}
BGA_KEEP = 4.8                       # (mm from the chip's centre: no via within; the outer balls at 4.225)
VIA_D, VIA_DRILL = 0.5, 0.3
EDGE = 0.35


def mm(v):
    return pcbnew.ToMM(v)


def dsn_xy(x, y):
    return x * 1000, -y * 1000


def rect(L, x0, y0, x1, y1, kind="keepout"):
    a, b = dsn_xy(x0, y1)
    c, d = dsn_xy(x1, y0)
    return f'    ({kind} "" (rect {L} {a:.0f} {b:.0f} {c:.0f} {d:.0f}))'


def chip_centre(board):
    p = board.FindFootprintByReference("U1").GetPosition()
    return mm(p.x), mm(p.y)


def bga_nets(board):
    return sorted({p.GetNetname() for p in board.FindFootprintByReference("U1").Pads() if p.GetNetname()})


def keepouts(board):
    out = []
    bb = board.GetBoardEdgesBoundingBox()
    x0, x1, y0, y1 = mm(bb.GetLeft()), mm(bb.GetRight()), mm(bb.GetTop()), mm(bb.GetBottom())
    for b in ((x0 - 1, y0 - 1, x0 + EDGE, y1 + 1), (x1 - EDGE, y0 - 1, x1 + 1, y1 + 1),
              (x0 - 1, y0 - 1, x1 + 1, y0 + EDGE), (x0 - 1, y1 - EDGE, x1 + 1, y1 + 1)):
        out += [rect(L, *b) for L in ("F.Cu", "B.Cu")]
    return out


def net_class(name, nets, width, clearance):
    via = f"Via[0-3]_{int(VIA_D * 1000)}:{int(VIA_DRILL * 1000)}_um"
    return (f'    (class {name} {" ".join(nets)}\n      (circuit (use_via "{via}"))\n'
            f"      (rule (width {width}) (clearance {clearance}))\n    )\n")


def patch_dsn(text, board):
    text = text.replace("(clearance 120)", "(clearance 100)", 1)   # (the board default: unused balls next to a BGA via)
    i = text.index('    (via "')
    text = text[:i] + "\n".join(keepouts(board)) + "\n" + text[i:]
    blocks = list(re.finditer(r"    \(class (\S+) (.*?)\n    \)\n", text, re.S))
    nets = []
    for m in blocks:
        nets += re.split(r"\s+", m.group(2).split("(circuit")[0].strip())
    quoted = {n.strip('"'): n for n in nets if n}
    usb = [quoted[n] for n in USB if n in quoted]
    bga = [quoted[n] for n in bga_nets(board) if n in quoted and n not in USB]
    pwr = [quoted[n] for n in PWR if n in quoted]
    rest = [q for n, q in quoted.items() if q not in set(bga) | set(pwr) | set(usb)]
    classes = (net_class("kicad_default", rest, 200, 120) + net_class("bga", bga, 100, 100)
               + net_class("pwr", pwr, 400, 150) + net_class("usb", usb, 200, 100))
    for other in ("kicad_default", "bga", "usb"):  # (KiCad: the larger of two classes' clearances; say so here too)
        classes += f"    (class_class (classes pwr {other}) (rule (clearance 150)))\n"
    text = text[:blocks[0].start()] + classes + text[blocks[-1].end():]
    for n in PLANES:                              # (one pin left: nothing for Freerouting to join; the vias do it)
        text = re.sub(r"(\(net " + re.escape(n) + r"\s+\(pins )(\S+)[^)]*\)", r"\1\2)", text)

    def grow(m):                                  # (0.4 / 0.45 mm vias drawn 0.5 for the hole-to-track rule)
        return re.sub(r"\(circle (\S+) 4[05]0\)", r"(circle \1 500)", m.group(0))
    return re.sub(r'\(padstack "Via\[0-3\]_4[05]0:300_um".*?\(attach off\)', grow, text, flags=re.S)


def route_round(board, k):
    for t in board.GetTracks():
        t.SetLocked(True)
    work = os.path.join(HERE, "scratch", "fr")
    dsn, ses, log = (os.path.join(work, f"round{k}.{e}") for e in ("dsn", "ses", "log"))
    if not pcbnew.ExportSpecctraDSN(board, dsn):
        sys.exit("DSN export failed")
    with open(dsn) as fh:
        text = patch_dsn(fh.read(), board)
    with open(dsn, "w") as fh:
        fh.write(text)
    if os.path.exists(ses):
        os.remove(ses)
    cmd = ["nice", "-n", "19", "java", "-Xmx4g", "-jar", JAR, "-de", dsn, "-do", ses,
           "--router.autorouter.max_passes=" + PASSES, "-mt", THREADS, "--gui.enabled=false"]
    with open(log, "w") as fh:
        rc = subprocess.run(cmd, stdout=fh, stderr=subprocess.STDOUT).returncode
    with open(log) as fh:
        out = fh.read()
    if rc != 0 or not os.path.exists(ses):
        sys.exit(f"Freerouting failed ({rc}), see {log}")
    if not pcbnew.ImportSpecctraSES(board, ses):
        sys.exit("SES import failed")
    done = re.findall(r"\((\d+) unrouted", out)
    print(f"round {k}: {done[-1] if done else '?'} connections left to Freerouting", flush=True)
    return int(done[-1]) if done else -1


def others_on(board, layer, net):
    shapes = []
    for f in board.GetFootprints():
        for p in f.Pads():
            if p.GetNetname() != net and p.IsOnLayer(layer):
                shapes.append(p.GetEffectiveShape(layer))
    for t in board.GetTracks():
        if t.GetNetname() != net and t.IsOnLayer(layer):
            shapes.append(t.GetEffectiveShape(layer))
    return shapes


def holes(board):
    out = [p.GetEffectiveHoleShape() for f in board.GetFootprints() for p in f.Pads() if p.GetDrillSize().x > 0]
    out += [v.GetEffectiveHoleShape() for v in board.GetTracks() if v.GetClass() == "PCB_VIA"]
    return out


def widen(board):
    """outside the ball array: every track to its net's width (WIDE, else 0.2 mm), stepping down until it keeps
    0.15 mm from other nets (0.12 for the BGA class's 0.1 mm tracks) and 0.2 mm from any hole"""
    cx, cy = chip_centre(board)
    edge = board.GetBoardEdgesBoundingBox()
    inset = pcbnew.BOX2I(pcbnew.VECTOR2I(edge.GetLeft() + MM(0.3), edge.GetTop() + MM(0.3)),
                         pcbnew.VECTOR2L(edge.GetWidth() - MM(0.6), edge.GetHeight() - MM(0.6)))
    count = 0
    for t in [t for t in board.GetTracks() if t.GetClass() == "PCB_TRACK"]:
        mid = (t.GetStart() + t.GetEnd()) / 2
        s, e = t.GetStart(), t.GetEnd()
        if any(abs(mm(p.x) - cx) < 5.2 and abs(mm(p.y) - cy) < 5.2 for p in (s, e)):
            continue
        if key(t) in DRAWN:                       # (the fan-out, the USB pairs, the 3 A path: drawn as they are)
            continue
        want = WIDE.get(t.GetNetname(), 0.2)
        old = t.GetWidth()
        if want <= mm(old) + 1e-6:
            continue
        sh = others_on(board, t.GetLayer(), t.GetNetname())
        hl = holes(board)
        w = want
        while w > mm(old) + 1e-6:
            t.SetWidth(MM(w))
            me = t.GetEffectiveShape(t.GetLayer())
            ok = not any(o.Collide(me, MM(0.151)) for o in sh)
            ok = ok and not any(h.Collide(me, MM(0.201)) for h in hl if not same_net_via(board, h, t))
            bbt = t.GetBoundingBox()
            ok = ok and inset.Contains(bbt.GetOrigin()) and inset.Contains(bbt.GetEnd())   # (0.3 mm from the edge)
            if ok:
                count += 1
                break
            w = round(w - 0.1, 3)
        else:
            t.SetWidth(old)
    return count


def same_net_via(board, hole, t):
    return False


DRAWN = set()                                 # (the fan-out and plane-via items, by position: never pruned)


def key(t):
    if t.GetClass() == "PCB_VIA":
        return ("v", t.GetPosition().x, t.GetPosition().y, t.GetNetname())
    return ("t", t.GetStart().x, t.GetStart().y, t.GetEnd().x, t.GetEnd().y, t.GetNetname())


def force_min(board):
    """what fix_narrow could not widen (Freerouting's 0.075 mm necks): 0.09 mm, JLC's multilayer minimum, where it
    keeps JLC's 0.09 mm from other nets and 0.2 mm from holes; returns the count widened"""
    n = 0
    for t in board.GetTracks():
        if t.GetClass() == "PCB_TRACK" and t.GetWidth() < MM(0.09) - 10:
            old = t.GetWidth()
            t.SetWidth(MM(0.09))
            me = t.GetEffectiveShape(t.GetLayer())
            if any(o.Collide(me, MM(0.0895)) for o in others_on(board, t.GetLayer(), t.GetNetname())) or \
                    any(h.Collide(me, MM(0.1995)) for h in holes(board)):
                t.SetWidth(old)
            else:
                n += 1
    return n


def solid_shells(board):
    """the USB-C sockets' shell pins (plated holes on GND): a solid joint to the pours, not thermal spokes"""
    n = 0
    for f in board.GetFootprints():
        if f.GetReference().startswith("J"):
            for p in f.Pads():
                if p.HasHole() and p.GetNetname() == "GND":
                    p.SetLocalZoneConnection(pcbnew.ZONE_CONNECTION_FULL)
                    n += 1
    return n


def fix_narrow(board):
    """Freerouting necks tracks down to 0.075 mm at pins: back to 0.1 mm (else JLC's multilayer 0.09) where the
    clearance (0.1 mm, holes 0.2 mm) allows; returns the ones left narrow"""
    left = []
    for t in [t for t in board.GetTracks() if t.GetClass() == "PCB_TRACK" and t.GetWidth() < MM(0.1) - 10]:
        old = t.GetWidth()
        sh = others_on(board, t.GetLayer(), t.GetNetname())
        hl = [h for h in holes(board)]
        for w in (0.1, 0.09):
            t.SetWidth(MM(w))
            me = t.GetEffectiveShape(t.GetLayer())
            if not any(o.Collide(me, MM(0.099)) for o in sh) and not any(h.Collide(me, MM(0.199)) for h in hl):
                break
        else:
            t.SetWidth(old)
            left.append(t.GetNetname())
    return left


def drop_one_sided_vias(board):
    gone = 0
    for v in [t for t in board.GetTracks() if t.GetClass() == "PCB_VIA" and t.GetNetname() not in PLANES
              and key(t) not in DRAWN]:         # (the drawn fan-out and plane vias are kept)
        c, r, n = v.GetPosition(), v.GetWidth(pcbnew.F_Cu) / 2, v.GetNetname()
        layers = {t.GetLayer() for t in board.GetTracks() if t.GetClass() == "PCB_TRACK" and t.GetNetname() == n
                  and min((t.GetStart() - c).EuclideanNorm(), (t.GetEnd() - c).EuclideanNorm()) <= r}
        layers |= {L for f in board.GetFootprints() for p in f.Pads() if p.GetNetname() == n
                   for L in (pcbnew.F_Cu, pcbnew.B_Cu) if p.IsOnLayer(L) and p.HitTest(c)}
        if len(layers) < 2:
            board.Delete(v)
            gone += 1
    return gone


def prune_dangling(board):
    """track ends that touch nothing of their net (left over after widening and rerouting) removed, repeatedly; the
    antenna's end pad extension (ANT_END) stays"""
    gone = 0
    while True:
        tracks = [t for t in board.GetTracks() if t.GetClass() == "PCB_TRACK" and t.GetNetname() != ""]
        cut = []
        for t in [t for t in tracks if key(t) not in DRAWN]:
            for e in (t.GetStart(), t.GetEnd()):
                n, L = t.GetNetname(), t.GetLayer()
                hit = any(o is not t and o.GetNetname() == n and o.GetClass() == "PCB_TRACK" and o.GetLayer() == L and
                          min((o.GetStart() - e).EuclideanNorm(), (o.GetEnd() - e).EuclideanNorm()) <= max(t.GetWidth(), o.GetWidth()) // 2
                          for o in tracks)
                hit = hit or any(v.GetClass() == "PCB_VIA" and v.GetNetname() == n and (v.GetPosition() - e).EuclideanNorm() <= v.GetWidth(L) // 2
                                 for v in board.GetTracks())
                hit = hit or any(p.GetNetname() == n and p.IsOnLayer(L) and p.HitTest(e) for f in board.GetFootprints() for p in f.Pads())
                hit = hit or (n in PLANES and any(z.GetNetname() == n and z.IsOnLayer(L) and z.GetFilledPolysList(L).Contains(e)
                                                 for z in board.Zones()))
                if not hit:
                    cut.append(t)
                    break
        if not cut:
            return gone
        for t in cut:
            board.Delete(t)
            gone += 1




def via_adder(board):
    gnd = board.FindNet("GND")

    def add(x, y):
        v = pcbnew.PCB_VIA(board)
        v.SetPosition(pcbnew.VECTOR2I(MM(x), MM(y)))
        v.SetWidth(MM(VIA_D))
        v.SetDrill(MM(VIA_DRILL))
        v.SetNet(gnd)
        board.Add(v)
        return True
    return add


def zone(board, layer, prio, net="GND", pts=None):
    """a pour on layer; pts = board mm (make_board's frame), default the whole board"""
    bb = board.GetBoardEdgesBoundingBox()
    z = pcbnew.ZONE(board)
    z.SetLayer(layer)
    z.SetNet(board.FindNet(net))
    ol = z.Outline()
    ol.NewOutline()
    if pts is None:
        corners = ((bb.GetLeft(), bb.GetTop()), (bb.GetRight(), bb.GetTop()), (bb.GetRight(), bb.GetBottom()),
                   (bb.GetLeft(), bb.GetBottom()))
    else:
        corners = [(MM(OX + x), MM(OY + y)) for x, y in pts]
    for x, y in corners:
        ol.Append(int(x), int(y))
    z.SetLocalClearance(MM(0.2))
    z.SetMinThickness(MM(0.2))
    z.SetThermalReliefGap(MM(0.25))
    z.SetThermalReliefSpokeWidth(MM(0.3))
    z.SetPadConnection(pcbnew.ZONE_CONNECTION_THERMAL)
    z.SetAssignedPriority(prio)
    z.SetIslandRemovalMode(pcbnew.ISLAND_REMOVAL_MODE_ALWAYS)
    board.Add(z)
    return z


def island_vias(board, add):
    """a GND pour piece with no via and no GND through-hole pad gets one via, as near its middle as clearances allow"""
    anchors = [t.GetPosition() for t in board.GetTracks() if t.GetClass() == "PCB_VIA" and t.GetNetname() == "GND"]
    anchors += [p.GetPosition() for f in board.GetFootprints() for p in f.Pads()
                if p.GetNetname() == "GND" and p.GetAttribute() == pcbnew.PAD_ATTRIB_PTH]
    added = 0
    for z in [z for z in board.Zones() if z.GetNetname() == "GND"]:
        for L in [L for L in (pcbnew.F_Cu, pcbnew.B_Cu) if z.IsOnLayer(L)]:
            polys = z.GetFilledPolysList(L)
            others = others_on(board, pcbnew.F_Cu, "GND") + others_on(board, pcbnew.B_Cu, "GND")
            hl = holes(board)
            for i in range(polys.OutlineCount()):
                ol = polys.Outline(i)
                if any(ol.PointInside(a) for a in anchors):
                    continue
                c = spot(ol, others, hl)
                if c is not None and add(mm(c.x), mm(c.y)):
                    anchors.append(c)
                    added += 1
    return added


def spot(ol, others, hl):
    bb = ol.BBox()
    ref = bb.Centre()
    step = MM(0.1)
    cands = [pcbnew.VECTOR2I(x, y) for x in range(bb.GetLeft(), bb.GetRight() + 1, step)
             for y in range(bb.GetTop(), bb.GetBottom() + 1, step)]
    cands.sort(key=lambda c: (c.x - ref.x) ** 2 + (c.y - ref.y) ** 2)
    r = MM(VIA_D / 2)
    for c in cands[:4000]:
        if not all(ol.PointInside(pcbnew.VECTOR2I(c.x + dx, c.y + dy)) for dx, dy in ((0, 0), (r, 0), (-r, 0), (0, r), (0, -r))):
            continue
        circ = pcbnew.SHAPE_CIRCLE(c, r)
        if not any(o.Collide(circ, MM(0.16)) for o in others) and not any(h.Collide(circ, MM(0.26)) for h in hl):
            return c
    return None


def set_classes(board, path):
    """the same classes in the project file, for KiCad's DRC"""
    pro = os.path.splitext(path)[0] + ".kicad_pro"
    with open(pro) as fh:
        d = json.load(fh)
    assign = {n: "BGA" for n in bga_nets(board)}
    assign.update({n: "PWR" for n in PWR})
    assign.update({n: "USB" for n in USB})
    d["net_settings"]["netclass_assignments"] = assign
    with open(pro, "w") as fh:
        json.dump(d, fh, indent=2)


def apply_fanout(board):
    u1 = board.FindFootprintByReference("U1")
    cx, cy = chip_centre(board)
    balls = {p.GetNumber(): p.GetNetname() for p in u1.Pads()}
    isl = make_board.SOC_ISLAND
    poly = [(x - (cx - OX), y - (cy - OY)) for x, y in isl]

    def in_strip(x, y):
        hit = False
        for (ax, ay), (bx, by) in zip(poly, poly[1:] + poly[:1]):
            if (ay > y) != (by > y) and x < ax + (y - ay) * (bx - ax) / (by - ay):
                hit = not hit
        return hit
    f = fanout4.Fanout(balls, in_strip).run()
    if f.failed:
        print("fan-out failed for", f.failed)
    for net, a, b, w in f.segs:
        t = pcbnew.PCB_TRACK(board)
        t.SetStart(pcbnew.VECTOR2I(MM(cx + a[0]), MM(cy + a[1])))
        t.SetEnd(pcbnew.VECTOR2I(MM(cx + b[0]), MM(cy + b[1])))
        t.SetWidth(MM(w))
        t.SetLayer(pcbnew.F_Cu)
        t.SetNet(board.FindNet(net))
        board.Add(t)
    for g, net in f.vias.items():
        x, y = fanout4.to_mm(g)
        v = pcbnew.PCB_VIA(board)
        v.SetPosition(pcbnew.VECTOR2I(MM(cx + x), MM(cy + y)))
        v.SetWidth(MM(fanout4.VIA_D))
        v.SetDrill(MM(fanout4.VIA_DRILL))
        v.SetNet(board.FindNet(net))
        board.Add(v)
    lp = sorted(fanout4.to_mm(g) for g, net in f.vias.items() if net == "DCDC_LP")
    for a, b in zip(lp, lp[1:]):              # (M1 / M2: the two DCDC_LP vias joined on L4, so both balls feed the coil)
        t = pcbnew.PCB_TRACK(board)
        t.SetStart(pcbnew.VECTOR2I(MM(cx + a[0]), MM(cy + a[1])))
        t.SetEnd(pcbnew.VECTOR2I(MM(cx + b[0]), MM(cy + b[1])))
        t.SetWidth(MM(0.4))
        t.SetLayer(pcbnew.B_Cu)
        t.SetNet(board.FindNet("DCDC_LP"))
        board.Add(t)
    print(f"fan-out: {len(f.done)} balls, {len(f.vias)} vias, {len(f.segs)} tracks", flush=True)


def inside(poly, x, y):
    hit = False
    for (ax, ay), (bx, by) in zip(poly, poly[1:] + poly[:1]):
        if (ay > y) != (by > y) and x < ax + (y - ay) * (bx - ax) / (by - ay):
            hit = not hit
    return hit


def plane_vias(board):
    """a 0.5 / 0.3 mm via beside every SMD pad of GND, +3V3 and VDD_SOC (not U1: its balls have their dog-bones),
    joined by a 0.3 mm track; the via 0.2 mm (copper) and 0.35 mm (hole) clear of every other net, never in a pad,
    a VDD_SOC via inside L3's island, a +3V3 via outside it"""
    isl = make_board.SOC_ISLAND
    edge = board.GetBoardEdgesBoundingBox()
    added, missed = 0, []
    pads = [p for f in board.GetFootprints() if f.GetReference() != "U1" for p in f.Pads()
            if p.GetNetname() in PLANES and p.GetAttribute() == pcbnew.PAD_ATTRIB_SMD]
    for p in pads:
        net = p.GetNetname()
        c = p.GetPosition()
        others = []
        for L in (pcbnew.F_Cu, pcbnew.B_Cu):
            others += [q.GetEffectiveShape(L) for f in board.GetFootprints() for q in f.Pads()
                       if q.IsOnLayer(L) and q.GetNetname() != net]
            others += [t.GetEffectiveShape(L) for t in board.GetTracks() if t.IsOnLayer(L) and t.GetNetname() != net]
        own = [q.GetEffectiveShape(pcbnew.F_Cu) for f in board.GetFootprints() for q in f.Pads()
               if q.IsOnLayer(pcbnew.F_Cu) and q.GetNetname() == net and q.GetAttribute() == pcbnew.PAD_ATTRIB_SMD]
        hl = holes(board)
        best = None
        half = max(p.GetSize().x, p.GetSize().y) / 2
        for k in range(0, 40):
            r = half + MM(0.35 + 0.05 * k)
            for a in range(0, 360, 15):
                import math
                v = pcbnew.VECTOR2I(int(c.x + r * math.cos(math.radians(a))), int(c.y + r * math.sin(math.radians(a))))
                x, y = mm(v.x) - OX, mm(v.y) - OY
                if not (0.7 < x < mm(edge.GetWidth()) - 0.7 and 0.7 < y < mm(edge.GetHeight()) - 0.7):
                    continue
                if net == "VDD_SOC" and not inside(isl, x, y):
                    continue
                if net == "+3V3" and inside(isl, x, y):
                    continue
                circ = pcbnew.SHAPE_CIRCLE(v, MM(0.25))
                if any(o.Collide(circ, MM(0.2)) for o in others) or any(o.Collide(circ, MM(0.0)) for o in own):
                    continue
                if any(h.Collide(circ, MM(0.3)) for h in hl):
                    continue
                seg = pcbnew.SHAPE_SEGMENT(c, v, MM(0.3))
                if any(o.Collide(seg, MM(0.15)) for o in others):
                    continue
                best = v
                break
            if best is not None:
                break
        if best is None:
            missed.append(f"{p.GetParentFootprint().GetReference()}.{p.GetNumber()}")
            continue
        via = pcbnew.PCB_VIA(board)
        via.SetPosition(best)
        via.SetWidth(MM(VIA_D))
        via.SetDrill(MM(VIA_DRILL))
        via.SetNet(board.FindNet(net))
        board.Add(via)
        t = pcbnew.PCB_TRACK(board)
        t.SetStart(c)
        t.SetEnd(best)
        t.SetWidth(MM(0.3))
        t.SetLayer(pcbnew.F_Cu)
        t.SetNet(board.FindNet(net))
        board.Add(t)
        added += 1
    print(f"plane vias: {added}, no room: {missed or 'none'}", flush=True)


def plane_zones(board):
    """L2 GND; L3 +3V3 round the VDD_SOC island (one outline with a 0.05 mm slit in from the left edge, so it stays a
    simple polygon for the DSN), and the island itself"""
    bb = board.GetBoardEdgesBoundingBox()
    W, H = mm(bb.GetWidth()), mm(bb.GetHeight())
    isl = make_board.SOC_ISLAND
    ys = isl[0][1] + 0.4                         # (the slit's y: just under the island's top left corner)
    x0 = isl[0][0]
    ring_ = [(x0, ys)] + isl[:0:-1] + [(x0, isl[0][1])]   # (round the island the other way: a hole)
    pts = [(0, 0), (W, 0), (W, H), (0, H), (0, ys + 0.05), (x0, ys + 0.05)]
    pts += [(x0, isl[-1][1])] + isl[-2:0:-1] + [isl[0], (x0, ys)] + [(0, ys)]
    zone(board, pcbnew.In1_Cu, 0, "GND")
    zone(board, pcbnew.In2_Cu, 0, "+3V3", pts)
    zone(board, pcbnew.In2_Cu, 1, "VDD_SOC", isl)
    del ring_


def main():
    path = sys.argv[1]
    if not os.path.exists(JAR):
        sys.exit(f"no {JAR}: sh fetch_freerouting.sh")
    board = pcbnew.LoadBoard(path)
    set_classes(board, path)
    for z in list(board.Zones()):
        board.Remove(z)
    for t in list(board.GetTracks()):
        board.Remove(t)
    astar.load_clearances(os.path.splitext(path)[0] + ".kicad_pro")
    apply_fanout(board)
    lines = pairs.route_pairs(board)
    power.route_power(board)
    plane_zones(board)
    plane_vias(board)
    print(f"{pairs.gnd_vias(board, lines)} GND vias along the USB pairs", flush=True)
    DRAWN.update(key(t) for t in board.GetTracks())
    pcbnew.ZONE_FILLER(board).Fill(board.Zones())
    board.Save(os.path.join(HERE, "scratch", "fanned.kicad_pcb"))
    if os.environ.get("FANOUT_ONLY"):
        board.Save(path)
        return
    for k in range(1, ROUNDS + 1):
        if route_round(board, k) == 0:
            break
    print(f"narrow left: {fix_narrow(board) or 'none'}", flush=True)
    print(f"{force_min(board)} tracks still under 0.09 mm set to 0.09 mm", flush=True)
    thin = [t for t in board.GetTracks() if t.GetClass() == "PCB_TRACK" and t.GetWidth() < MM(0.09) - 10]
    for t in thin:                                # (JLC's minimum is 0.09: finish.py joins these again)
        board.Delete(t)
    print(f"{len(thin)} necks under 0.09 mm taken out for the A* finish", flush=True)
    print(f"widened {widen(board)} tracks", flush=True)
    print(f"{drop_one_sided_vias(board)} one-sided vias, {prune_dangling(board)} loose track ends removed", flush=True)
    zone(board, pcbnew.F_Cu, 0)
    zone(board, pcbnew.B_Cu, 0)
    vb = zone(board, pcbnew.F_Cu, 2, "VBUS_DEV", VBUS_POUR)     # (Q2 -> J1: wider than the 0.6 mm lead-in)
    vb.SetPadConnection(pcbnew.ZONE_CONNECTION_FULL)
    vb.SetLocalClearance(MM(0.15))
    pcbnew.ZONE_FILLER(board).Fill(board.Zones())
    add = via_adder(board)
    bb = board.GetBoardEdgesBoundingBox()
    x0, x1, y0, y1 = mm(bb.GetLeft()), mm(bb.GetRight()), mm(bb.GetTop()), mm(bb.GetBottom())
    st = stitch(board, add, [(x0, y0), (x1, y0), (x1, y1), (x0, y1)], spacing=4.0, edge=1.0)
    pcbnew.ZONE_FILLER(board).Fill(board.Zones())
    isl = island_vias(board, add)
    pcbnew.ZONE_FILLER(board).Fill(board.Zones())
    print(f"{len(st)} stitching vias, {isl} island vias")
    print(f"{solid_shells(board)} socket shell pins joined solid to the GND pours", flush=True)
    pcbnew.ZONE_FILLER(board).Fill(board.Zones())
    board.Save(path)
    left = finish.finish(board, path)             # (what Freerouting left open)
    pcbnew.ZONE_FILLER(board).Fill(board.Zones())
    board.Save(path)
    print("clearance errors left after drc_fix:", drc_fix.fix(board, path), flush=True)
    print("dangling items removed:", drc_fix.drop_dangling(board, path), flush=True)
    print("saved", path, "- left open:", left or "none")


if __name__ == "__main__":
    main()
