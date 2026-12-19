"""Bridge board, 4 layers (L1 parts + signals, L2 GND, L3 +3V3 with a VDD_SOC strip, L4 signals + GND): bridge.kicad_pcb from the schematic's netlist, every part on top.

  KP=/Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/3.9/bin/python3.9
  kicad-cli sch export netlist --format kicadxml -o layout/scratch/bridge.net.xml bridge.kicad_sch
  $KP layout/make_board.py layout/scratch/bridge.net.xml layout/bridge.kicad_pcb

The big parts (sockets, coils, chip, buttons, regulators) sit where FIXED says; every other part goes, in order,
to the free spot nearest its target: a decoupling capacitor next to the ball its schematic note names (the ball
projected out to the chip's nearest side), any other part next to the pads it connects to (power and ground left
out). Board frame: x right, y down, origin the top left corner; KiCad's page = (100 + x, 100 + y).
"""
import math
import os
import re
import sys
import xml.etree.ElementTree as ET

import pcbnew

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
SYSLIB = "/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints"
LIBS = {"bridge": os.path.join(ROOT, "bridge.pretty")}
MM = pcbnew.FromMM
OX = OY = 100.0
W, H = (float(v) for v in os.environ.get("SIZE", "50x40").split("x"))
CHIP = (21.0, 17.0)
POWER = {"GND", "+3V3", "+5V", "VDD_SOC", "VIN_SYS"}
GAP = 0.3                     # between courtyards
CHIP_ROOM = 6.3               # no small part nearer the chip's centre than this (its fan-out ring), on x or y

# ref: (x, y, rotation). USB-C: rotation 0 = opening down (+y), 180 = up, 90 = right, 270 = left.
FIXED = {
    "U1": (CHIP[0], CHIP[1], 0),
    "J3": (10.5, H - 3.7, 0),          # controller socket, bottom edge, under the host pair
    "J1": (31.5, H - 3.7, 0),          # iPad socket, bottom edge
    "J2": (W - 3.7, 7.5, 90),          # charger, right edge
    "L1": (10.4, 19.9, 0),             # RT1062 DCDC coil: pad 2 (VDD_SOC) faces the chip, on L3's VDD_SOC island
    "L2": (41.0, 25.5, 0),             # 5 V buck coil
    "U8": (41.0, 19.0, 0),             # TPS565201
    "U4": (36.0, 7.0, 0),              # AMS1117-3.3
    "SW1": (4.5, 3.6, 0),              # RESET
    "SW2": (13.0, 3.6, 0),             # BOOT
    "Q1": (42.75, 35.6, 270),           # iPad 5 V switch, board side (+5V): the two PMOS side by side, 3 A, turned
    #                                     so its source faces Q2's (IPAD_S: one short diagonal)
    "Q2": (38.95, 35.6, 90),            #   iPad side (VBUS_DEV), next to J1's VBUS pins
    "D4": (22.4, 30.7, 0),             # iPad VBUS TVS: left of J1 (by its A4 / B9 VBUS pad), out of the buck -> Q1 way
    "U3": (26.5, 27.0, 0),             # iPad USB ESD, flow-through: the device pair runs left to right through it
    "U6": (15.5, 27.0, 180),           # controller USB ESD: the host pair runs right to left through it
}
# decoupling: the schematic note -> the balls the caps go next to, one cap after the other
NOTE_BALLS = {
    "NVCC_GPIO/EMC/SD, VDD_HIGH_IN, VDDA_ADC": ["F10"],
    "NVCC group": ["E6", "J10"], "VDD_SNVS_IN M9": ["M9"],
}
NOTE_SPOT = {"DCDC_IN L1/L2": (15.0, 25.2)}   # (L1 / L2 balls: the coil fills the chip's left side; these sit under it)
SOC_SPOT = (13.0, 13.0)        # the VDD_SOC caps: on L3's VDD_SOC island, above L1 and left of the chip
# L3 (In2): the VDD_SOC island (board mm, clockwise); the +3V3 plane goes round it (route4.py)
SOC_ISLAND = [(9.6, 10.4), (15.8, 10.4), (15.8, 16.15), (22.6, 16.15), (22.6, 17.85), (15.8, 17.85), (15.8, 21.8), (9.6, 21.8)]
BIG = ("U", "J", "Q", "Y", "SW")
# kept free of parts: the strip under the chip where both USB pairs run sideways to their sockets (on L1, over L2's GND)
# kept free of parts: the two USB pairs' ways (pairs.py): down from the chip, sideways through the ESD chips, down
# into the sockets
LANES = [(19.4, 21.8, 21.3, 28.4), (11.8, 25.6, 21.3, 28.4), (10.0, 25.6, 12.0, 31.5),      # host pair -> J3
         (21.3, 21.8, 23.2, 28.4), (21.3, 25.6, 33.0, 28.4), (31.0, 25.6, 33.0, 31.5)]      # device pair -> J1
OVERRIDE = {"C26": "L2", "C27": "L2", "C28": "Q1", "C29": "U5", "C25": "J1", "TP1": "SW1", "TP2": "SW1",
            "TP3": "SW1", "TP4": "SW1", "TP5": "SW1"}


def design_anchors():
    """parts on power nets only go next to the part they serve: the IC or socket before them in design.py"""
    sys.path.insert(0, os.path.join(ROOT, "gen"))
    import design
    count, last, out = {}, {}, {}
    for p in design.PARTS:
        pre = p["prefix"]
        if pre.startswith("#"):
            continue
        count[pre] = count.get(pre, 0) + 1
        ref = f"{pre}{count[pre]}"
        if pre in BIG:
            last[p["block"]] = ref
        elif p["block"] in last:
            out[ref] = last[p["block"]]
    out.update(OVERRIDE)
    return out


HINT = design_anchors()


def read_notes():
    import csv
    with open(os.path.join(ROOT, "bridge-parts.csv")) as fh:
        return {r["ref"]: r["note"] for r in csv.DictReader(fh)}


def read_netlist(path):
    t = ET.parse(path)
    comps = {}
    for c in t.iter("comp"):
        fields = {f.get("name"): f.text for f in c.iter("field")}
        comps[c.get("ref")] = dict(fp=c.findtext("footprint"), value=c.findtext("value"), note=fields.get("note", ""),
                                   lcsc=fields.get("LCSC", "") or fields.get("lcsc", ""))
    pins = {}
    for n in t.iter("net"):
        name = n.get("name").lstrip("/")
        if name.startswith("unconnected"):
            continue
        for nd in n.iter("node"):
            pins[(nd.get("ref"), nd.get("pin"))] = name
    notes = read_notes()
    for ref, c in comps.items():
        c["note"] = notes.get(ref, "")
    return comps, pins


def load_fp(fpid):
    lib, name = fpid.split(":")
    path = LIBS.get(lib, os.path.join(SYSLIB, lib + ".pretty"))
    f = pcbnew.FootprintLoad(path, name)
    if f is None:
        sys.exit(f"footprint {fpid} not found")
    f.SetFPID(pcbnew.LIB_ID(lib, name))
    return f


def page(x, y):
    return pcbnew.VECTOR2I(MM(OX + x), MM(OY + y))


def court(f):
    """the courtyard box in board mm (x0, y0, x1, y1)"""
    cy = f.GetCourtyard(pcbnew.F_CrtYd)
    bb = cy.BBox() if cy.OutlineCount() else f.GetBoundingBox(False)
    return (pcbnew.ToMM(bb.GetLeft()) - OX, pcbnew.ToMM(bb.GetTop()) - OY,
            pcbnew.ToMM(bb.GetRight()) - OX, pcbnew.ToMM(bb.GetBottom()) - OY)


def overlap(a, b, g=GAP):
    return not (a[2] + g <= b[0] or b[2] + g <= a[0] or a[3] + g <= b[1] or b[3] + g <= a[1])


def put(f, x, y, rot):
    f.SetOrientation(pcbnew.EDA_ANGLE(rot, pcbnew.DEGREES_T))
    f.SetPosition(page(x, y))


def ball_xy(f, ball):
    p = next(p for p in f.Pads() if p.GetNumber() == ball)
    return pcbnew.ToMM(p.GetPosition().x) - OX, pcbnew.ToMM(p.GetPosition().y) - OY


def projected(x, y):
    """a point inside the chip -> the spot just outside its nearest side"""
    dx, dy = x - CHIP[0], y - CHIP[1]
    if abs(dx) >= abs(dy):
        return CHIP[0] + math.copysign(CHIP_ROOM + 0.6, dx), y
    return x, CHIP[1] + math.copysign(CHIP_ROOM + 0.6, dy)


def in_chip_room(box):
    cx0, cy0 = CHIP[0] - CHIP_ROOM, CHIP[1] - CHIP_ROOM
    cx1, cy1 = CHIP[0] + CHIP_ROOM, CHIP[1] + CHIP_ROOM
    return overlap(box, (cx0, cy0, cx1, cy1), 0)


def place_free(f, target, boxes, sig_pads):
    """the free spot nearest target (courtyards GAP apart, 0.4 mm inside the board, out of the chip's ring); the
    rotation that brings the part's signal pads nearest the target"""
    tx, ty = target
    best = None
    for r in range(0, 200):
        rad = r * 0.25
        cands = ring(tx, ty, rad)
        for x, y in cands:
            for rot in (0, 90, 180, 270):
                put(f, x, y, rot)
                b = court(f)
                if b[0] < 0.4 or b[1] < 0.4 or b[2] > W - 0.4 or b[3] > H - 0.4:
                    continue
                if in_chip_room(b) or any(overlap(b, o) for o in boxes) or any(overlap(b, k, 0) for k in LANES):
                    continue
                d = sum(math.hypot(pcbnew.ToMM(p.GetPosition().x) - OX - tx, pcbnew.ToMM(p.GetPosition().y) - OY - ty)
                        for p in f.Pads() if p.GetNumber() in sig_pads) if sig_pads else 0
                score = rad + 0.3 * d
                if best is None or score < best[0]:
                    best = (score, x, y, rot)
        if best is not None and rad > best[0] + 0.5:
            break
    if best is None:
        sys.exit(f"no room for {f.GetReference()}")
    put(f, best[1], best[2], best[3])
    return court(f)


def ring(cx, cy, rad):
    if rad == 0:
        return [(cx, cy)]
    n = max(8, int(2 * math.pi * rad / 0.25))
    return [(cx + rad * math.cos(2 * math.pi * k / n), cy + rad * math.sin(2 * math.pi * k / n)) for k in range(n)]


def main():
    comps, pins = read_netlist(sys.argv[1])
    out = sys.argv[2]
    board = pcbnew.BOARD()
    board.SetCopperLayerCount(4)
    board.SetLayerType(pcbnew.In1_Cu, pcbnew.LT_POWER)
    board.SetLayerType(pcbnew.In2_Cu, pcbnew.LT_POWER)
    nets = {}
    for n in sorted(set(pins.values())):
        ni = pcbnew.NETINFO_ITEM(board, n)
        board.Add(ni)
        nets[n] = ni
    fps = {}
    for ref, c in comps.items():
        if not c["fp"]:
            continue
        f = load_fp(c["fp"])
        f.SetReference(ref)
        f.SetValue(c["value"])
        board.Add(f)
        for p in f.Pads():
            n = pins.get((ref, p.GetNumber()))
            if n:
                p.SetNet(nets[n])
        fps[ref] = f
    boxes = []
    for ref, (x, y, rot) in FIXED.items():
        put(fps[ref], x, y, rot)
        boxes.append(court(fps[ref]))
    u1 = fps["U1"]
    note_used = {}
    placed = set(FIXED)

    def target(ref):
        c = comps[ref]
        note = c["note"]
        f = fps[ref]
        netset = {p.GetNetname() for p in f.Pads()}
        if ref.startswith("C") and "VDD_SOC" in netset and "GND" in netset:
            return SOC_SPOT, ["1"]
        if ref.startswith("C") and note in NOTE_SPOT:
            return NOTE_SPOT[note], ["1"]
        if ref.startswith("C") and note in NOTE_BALLS:
            k = note_used.get(note, 0)
            note_used[note] = k + 1
            balls = NOTE_BALLS[note]
            return projected(*ball_xy(u1, balls[k % len(balls)])), ["1"]
        pts, sig = [], []
        for p in f.Pads():
            n = p.GetNetname()
            if not n or n in POWER:
                continue
            for r2, f2 in fps.items():
                if r2 == ref or r2 not in placed:
                    continue
                for q in f2.Pads():
                    if q.GetNetname() == n:
                        x, y = pcbnew.ToMM(q.GetPosition().x) - OX, pcbnew.ToMM(q.GetPosition().y) - OY
                        if r2 == "U1":
                            x, y = projected(x, y)
                        pts.append((x, y))
                        sig.append(p.GetNumber())
        if not pts and ref in HINT:
            if HINT[ref] not in placed:
                return None, []
            h = fps[HINT[ref]]
            return (pcbnew.ToMM(h.GetPosition().x) - OX, pcbnew.ToMM(h.GetPosition().y) - OY), []
        if not pts:
            return None, []
        return (sum(p[0] for p in pts) / len(pts), sum(p[1] for p in pts) / len(pts)), sig

    def size(ref):
        b = court(fps[ref])
        return (b[2] - b[0]) * (b[3] - b[1])

    def decoupling(ref):
        nets_ = {p.GetNetname() for p in fps[ref].Pads()}
        return ref.startswith("C") and (comps[ref]["note"] in NOTE_BALLS or comps[ref]["note"] in NOTE_SPOT or nets_ == {"VDD_SOC", "GND"})

    # the chip's decoupling first (nearest its balls), then the rest, biggest first
    todo = sorted([r for r in fps if r not in placed], key=lambda r: (not decoupling(r), -size(r)))
    while todo:
        # the biggest part that already has a target among the placed ones; else the biggest of all, by the chip
        for ref in todo:
            t, sig = target(ref)
            if t is not None:
                break
        else:
            ref, t, sig = todo[0], CHIP, []
        boxes.append(place_free(fps[ref], t, boxes, set(sig)))
        placed.add(ref)
        todo.remove(ref)
        print(f"{ref:5s} at {pcbnew.ToMM(fps[ref].GetPosition().x) - OX:6.2f} {pcbnew.ToMM(fps[ref].GetPosition().y) - OY:6.2f}")
    outline(board)
    for f in fps.values():               # (references small, on the fab layer only: the silk stays clean)
        f.Reference().SetLayer(pcbnew.F_Fab)
    board.SetFileName(out)
    board.Save(out)
    print("saved", out)


def outline(board):
    pts = [(0, 0), (W, 0), (W, H), (0, H)]
    for (x0, y0), (x1, y1) in zip(pts, pts[1:] + pts[:1]):
        s = pcbnew.PCB_SHAPE(board)
        s.SetShape(pcbnew.SHAPE_T_SEGMENT)
        s.SetStart(page(x0, y0))
        s.SetEnd(page(x1, y1))
        s.SetLayer(pcbnew.Edge_Cuts)
        s.SetWidth(MM(0.1))
        board.Add(s)


if __name__ == "__main__":
    main()
