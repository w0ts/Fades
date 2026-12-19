"""The RT1062's BGA fan-out on 4 layers (the board's U1 must be at rotation 0), drawn before Freerouting:

  - USB pairs on L1, no via: HOST_DP (P7) straight down, HOST_DN (N7) down the channel P6|P7, DEV_DN (M8) down the
    channel N7|N8 / P7|P8, DEV_DP (L8) one step right then down the channel M9|M10 / N9|N10 / P9|P10 (P8 leaves
    between the two device tracks, to a via just below the chip); pairs.py takes them on from the stub ends;
  - signal balls of the outer two rings (and inner ones where a straight channel is free) out on L1 between the balls;
  - every other ball (all power and ground balls, the inner signals) a dog-bone: a short track to a via in one of its
    four diagonal gaps. GND vias reach L2, +3V3 vias L3, VDD_SOC vias L3's VDD_SOC strip; signal vias go on in L4.

Rules (JLC, multilayer): via 0.4 / 0.3 mm (the smallest without the small-via charge); 0.46 mm from a gap to each
ball centre leaves 0.11 mm to a 0.30 mm ball pad (JLC: 0.1, 0.09 for BGA on multilayer). Via hole to track 0.2 mm:
a via's centre stays 0.40 mm from any other net's track centre line (0.15 + 0.2 + 0.05), so no track of another net
in the four channel points next to a via. Tracks between balls 0.1 mm, 0.125 mm from the ball pads.

Grid as fanout.py: node (u, v), u = 2 * column, v = 2 * row; balls even/even, gaps odd/odd; exits at -1 / 27.
"""
import math

PITCH = 0.65
H = PITCH / 2
N = 14
LO, HI = -1, 27
ROWS = "ABCDEFGHJKLMNP"
VIA_D, VIA_DRILL = 0.4, 0.3
TRACK = 0.1
BONE = 0.2
HOLE_TRACK = VIA_DRILL / 2 + 0.2 + TRACK / 2     # 0.40 mm, via centre to another net's 0.1 mm track centre
BONE_HOLE = VIA_DRILL / 2 + 0.2 + BONE / 2       # 0.45 mm for a 0.2 mm dog-bone
STUB = 5.4                                       # exits run out to +-5.4 mm (the package edge at 5.0)
PWR = {"GND", "+3V3", "VDD_SOC", "DCDC_LP"}

USB_PATHS = {
    "P7": [(12, 26), (12, 27)],
    "N7": [(12, 24), (11, 25), (11, 26), (11, 27)],
    "M8": [(14, 22), (13, 23), (13, 24), (13, 25), (13, 26), (13, 27)],
    "L8": [(14, 20), (15, 21), (16, 21), (17, 21), (17, 22), (17, 23), (17, 24), (17, 25), (17, 26), (17, 27)],
}


def ball_uv(name):
    return 2 * (int(name[1:]) - 1), 2 * ROWS.index(name[0])


def to_mm(node):
    return (node[0] - (N - 1)) * H, (node[1] - (N - 1)) * H


def ring(uv):
    u, v = uv
    return min(u, v, HI - 1 - u, HI - 1 - v) // 2


def seg_dist(p, a, b):
    ax, ay = a
    bx, by = b
    dx, dy = bx - ax, by - ay
    L = dx * dx + dy * dy
    t = 0.0 if L == 0 else max(0.0, min(1.0, ((p[0] - ax) * dx + (p[1] - ay) * dy) / L))
    return math.hypot(p[0] - ax - t * dx, p[1] - ay - t * dy)


class Fanout:
    def __init__(self, balls, in_strip):
        """balls: {name: net or ''}; in_strip(x, y) -> True inside L3's VDD_SOC strip (chip-local mm)"""
        self.balls = balls
        self.owner = {ball_uv(b): n for b, n in balls.items()}
        self.in_strip = in_strip
        self.node_net = {}        # top-layer nodes in use -> net
        self.segs = []            # (net, (x, y), (x, y), width) chip-local mm, top layer
        self.vias = {}            # gap node -> net
        self.done = set()
        self.bones = []
        self.failed = []

    # ------------------------------------------------------------------ checks
    def node_free(self, node, net):
        u, v = node
        if not (LO <= u <= HI and LO <= v <= HI):
            return False
        if u % 2 == 0 and v % 2 == 0 and 0 <= u <= 26 and 0 <= v <= 26:
            return self.owner.get(node) == net
        if self.node_net.get(node, net) != net:
            return False
        if node in self.vias and self.vias[node] != net:
            return False
        return True

    def track_ok(self, net, pts, width=TRACK):
        """a track (chip-local mm points) of net keeps the hole rule to every via of another net"""
        need = VIA_DRILL / 2 + 0.2 + width / 2
        for g, n in self.vias.items():
            if n == net:
                continue
            c = to_mm(g)
            if any(seg_dist(c, a, b) < need - 1e-9 for a, b in zip(pts, pts[1:])):
                return False
        return True

    def via_ok(self, gap, net):
        if gap in self.vias:
            return self.vias[gap] == net         # (two balls of one net may share a via)
        if self.node_net.get(gap, net) != net:
            return False
        c = to_mm(gap)
        for n, a, b, w in self.segs:
            if n != net and seg_dist(c, a, b) < VIA_DRILL / 2 + 0.2 + w / 2 - 1e-9:
                return False
        # (vias are never closer than 0.65 mm: gaps are 2 half-steps apart; hole to hole 0.35 mm)
        return True

    # ------------------------------------------------------------------ adding
    def add_path(self, net, nodes, stub=True):
        pts = [to_mm(n) for n in nodes]
        u, v = nodes[-1]
        if stub:
            x, y = pts[-1]
            pts.append((-STUB, y) if u == LO else (STUB, y) if u == HI else (x, -STUB) if v == LO else (x, STUB))
        if not self.track_ok(net, pts):
            return False
        for n in nodes:
            self.node_net[n] = net
        for a, b in zip(pts, pts[1:]):
            self.segs.append((net, a, b, TRACK))
        return True

    def add_bone(self, ball, net, gap):
        a, c = to_mm(ball), to_mm(gap)
        need = VIA_DRILL / 2 + 0.2 + BONE / 2
        for g, n in self.vias.items():
            if n != net and seg_dist(to_mm(g), a, c) < need - 1e-9:
                return False
        self.vias[gap] = net
        self.node_net[gap] = net
        self.bones.append((ball, gap))
        self.segs.append((net, a, c, BONE))
        return True

    # ------------------------------------------------------------------ strategies
    def straight_escape(self, b, net):
        """ball -> a diagonal gap -> straight along that channel to the nearest exit"""
        u, v = ball_uv(b)
        dist = {"L": u, "R": 26 - u, "T": v, "B": 26 - v}
        for side in sorted(dist, key=dist.get):
            for s in (-1, 1):
                if side in "TB":
                    dv = -1 if side == "T" else 1
                    g = (u + s, v + dv)
                    line = [(g[0], y) for y in (range(g[1], LO - 1, -1) if side == "T" else range(g[1], HI + 1))]
                else:
                    du = -1 if side == "L" else 1
                    g = (u + du, v + s)
                    line = [(x, g[1]) for x in (range(g[0], LO - 1, -1) if side == "L" else range(g[0], HI + 1))]
                nodes = [(u, v)] + line
                if all(self.node_free(n, net) for n in nodes[1:]) and self.add_path(net, nodes):
                    return True
        return False

    def options(self, b):
        u, v = ball_uv(b)
        net = self.balls[b]
        return sum(1 for du in (-1, 1) for dv in (-1, 1) if self.via_ok((u + du, v + dv), net))

    def bone(self, b, net):
        u, v = ball_uv(b)
        gaps = [(u + du, v + dv) for du in (-1, 1) for dv in (-1, 1)]
        out = (u - 13, v - 13)

        def pref(g):
            x, y = to_mm(g)
            inside = self.in_strip(x, y)
            if net == "VDD_SOC":
                bad = not inside
            elif net == "+3V3":
                bad = inside
            else:
                bad = False
            outward = (g[0] - u) * out[0] + (g[1] - v) * out[1]      # (power: outward gaps first, leave the inner ones)
            return (bad, -outward if net in PWR else outward)
        for g in sorted(gaps, key=pref):
            if pref(g)[0]:
                continue
            if self.via_ok(g, net) and self.add_bone((u, v), net, g):
                return True
        return False

    def run(self):
        for b, path in USB_PATHS.items():
            if not self.add_path(self.balls[b], path):
                raise RuntimeError(f"USB path {b}")
            self.done.add(b)
        live = [b for b, n in self.balls.items() if n and b not in self.done]
        sig = sorted([b for b in live if self.balls[b] not in PWR], key=lambda b: ring(ball_uv(b)))
        pwr = sorted([b for b in live if self.balls[b] in PWR], key=lambda b: ring(ball_uv(b)))
        for b in [b for b in sig if ring(ball_uv(b)) == 0]:
            u, v = ball_uv(b)
            side = min((u, "L"), (26 - u, "R"), (v, "T"), (26 - v, "B"))[1]
            end = {"L": (LO, v), "R": (HI, v), "T": (u, LO), "B": (u, HI)}[side]
            if self.add_path(self.balls[b], [(u, v), end]):
                self.done.add(b)
        for b in [b for b in sig if ring(ball_uv(b)) == 1]:
            if self.straight_escape(b, self.balls[b]):
                self.done.add(b)
        todo = list(pwr)
        while todo:                              # (the ball with the fewest free gaps first)
            b = min(todo, key=lambda x: (self.options(x), ring(ball_uv(x))))
            todo.remove(b)
            if self.bone(b, self.balls[b]):
                self.done.add(b)
            else:
                self.failed.append(b)
        for b in [b for b in sig if b not in self.done]:
            if self.bone(b, self.balls[b]) or self.straight_escape(b, self.balls[b]):
                self.done.add(b)
            else:
                self.failed.append(b)
        return self
