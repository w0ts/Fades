"""The 3 A path to the iPad, drawn before Freerouting with astar.py (KiCad's Python, called by route.py):
the buck's output (L2) -> the bulk cap and Q1 (+5V), Q1 -> Q2 (IPAD_S, the back-to-back PMOS' common source),
Q2 -> J1's VBUS pads (VBUS_DEV), 1.0 mm on L1 (0.15 mm from other nets, the PWR class); J1's second VBUS pad
pair joins the first on L4 (0.6 mm, the pads' own width), since the USB pair fills L1 between them.
"""
import pcbnew

import astar

TRUNK = [            # (net, (ref, pad), (ref, pad), width); IPAD_S first: the short diagonal between the sources
    ("IPAD_S", ("Q1", "2"), ("Q2", "2"), 1.0),
    ("+5V", ("L2", "2"), ("C26", "1"), 1.0),
    ("+5V", ("L2", "2"), ("Q1", "3"), 1.0),
    ("+5V", ("Q1", "3"), ("C28", "1"), 1.0),
    ("VBUS_DEV", ("Q2", "3"), ("J1", "A9"), 1.0),
]
LEAD = {("J1", "A9"): (-1.4, 0.6)}   # (pad -> (y offset of the wide track's end, width of the last bit): between
#                                     the socket's CC pad and its shell pin only the pad's own 0.6 mm fits)
VBUS_JOIN = ("VBUS_DEV", ("J1", "A9"), ("J1", "A4"), 0.6)
WIDTHS = {}


def xy(board, ref, num):
    p = [q for q in board.FindFootprintByReference(ref).Pads() if q.GetNumber() == num][0]
    return astar.mm(p.GetPosition().x), astar.mm(p.GetPosition().y)


def route_power(board):
    """returns the connections it could not draw"""
    missed = []
    for net, a, b, w0 in TRUNK:
        pa, pb = xy(board, *a), xy(board, *b)
        end = pb
        if b in LEAD:
            dy, lw = LEAD[b]
            end = (pb[0], pb[1] + dy)
        for w in (w0, 0.8, 0.6):                  # (narrower only where 1 mm does not reach the pads)
            g = astar.Grid(board, {net}, pa, end, w, margin=4.0, layers=(pcbnew.F_Cu,), vias=False, clr=0.2)
            p = g.route(pa, end, relax=3, turn_cost=1.0)
            if p is not None:
                astar.lay(board, net, g.corners(p, pa, end), w)
                if end != pb:
                    astar.track(board, net, end, pb, lw)
                WIDTHS[f"{net} {a[0]}-{b[0]}"] = w
                break
        else:
            missed.append(f"{net} {a[0]}-{b[0]}")
    net, a, b, w = VBUS_JOIN
    pa, pb = xy(board, *a), xy(board, *b)
    g = astar.Grid(board, {net}, pa, pb, w, margin=3.0, clr=0.15)
    p = g.route(pa, pb, relax=2, turn_cost=1.0, via_cost=10.0)
    if p is None:
        missed.append(f"{net} {a[0]}.{a[1]}-{b[1]}")
    else:
        astar.lay(board, net, g.corners(p, pa, pb), w)
    print(f"3 A path: {len(TRUNK) + 1 - len(missed)} of {len(TRUNK) + 1} drawn, widths {WIDTHS}"
          + (f", missed {missed}" if missed else ""), flush=True)
    return missed
