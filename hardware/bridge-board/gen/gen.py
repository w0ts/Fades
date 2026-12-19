"""Write the bridge board schematic (KiCad 8+ format) from design.py."""
import re
import sys
import uuid
from sexp import Q, dump
import lib
import design

OUT = sys.argv[1]
PROJECT = 'bridge'
ROOT = str(uuid.uuid5(uuid.NAMESPACE_URL, 'fades-bridge-root'))
G = 1.27
STUB = 2.54
_n = [0]


def uid():
    _n[0] += 1
    return Q(str(uuid.uuid5(uuid.NAMESPACE_URL, 'fades-bridge-%d' % _n[0])))


def snap(v, g=2.54):
    return round(v / g) * g


SY6280 = lib.box_symbol('bridge', 'SY6280AAC', 'U',
                        left=[('5', 'IN', 'power_in'), ('4', 'EN', 'input'), ('3', 'ISET', 'passive')],
                        right=[('1', 'OUT', 'power_out'), ('2', 'GND', 'power_in')],
                        footprint='Package_TO_SOT_SMD:SOT-23-5')


TPS25751S = lib.box_symbol('bridge', 'TPS25751S', 'U',
    left=[('26', 'VBUS', 'power_in'), ('28', 'PP5V', 'power_in'), ('19', 'VSYS', 'power_in'), ('32', 'VIN_3V3', 'power_in'),
          ('24', 'CC1', 'bidirectional'), ('25', 'CC2', 'bidirectional'), ('2', 'ADCIN1', 'input'), ('3', 'ADCIN2', 'input'),
          ('9', 'I2Ct_SCL', 'input'), ('8', 'I2Ct_SDA', 'bidirectional'), ('10', 'I2Ct_IRQ', 'output'),
          ('16', 'I2Cc_SCL', 'output'), ('15', 'I2Cc_SDA', 'bidirectional'), ('17', 'I2Cc_IRQ', 'input')],
    right=[('21', 'GATE_VBUS', 'output'), ('20', 'GATE_VSYS', 'output'), ('1', 'LDO_3V3', 'power_out'), ('4', 'LDO_1V5', 'power_out'),
           ('5', 'GPIO0', 'passive'), ('6', 'GPIO1', 'passive'), ('7', 'GPIO2', 'passive'), ('18', 'GPIO3', 'passive'),
           ('22', 'GPIO4/USB_P', 'passive'), ('23', 'GPIO5/USB_N', 'passive'), ('31', 'GPIO6', 'passive'),
           ('30', 'GPIO7', 'passive'), ('13', 'GPIO11', 'passive'), ('11', 'GND', 'power_in')],
    width=25.4, footprint='Package_DFN_QFN:QFN-32-1EP_4x4mm_P0.4mm_EP2.9x2.9mm')
# the second pins of doubled supplies, and the exposed pad
for num, name, et, ref in (('27', 'VBUS', 'passive', '26'), ('29', 'PP5V', 'passive', '28'), ('12', 'GND', 'passive', '11'),
                           ('14', 'GND', 'passive', '11'), ('33', 'GND', 'passive', '11')):
    unit = [u for u in TPS25751S if isinstance(u, list) and u[0] == 'symbol' and str(u[1]).endswith('_1_1')][0]
    src = [p for p in unit if isinstance(p, list) and p[0] == 'pin' and str(p[6][1]) == ref][0]
    import copy as _c
    dup = _c.deepcopy(src); dup[1] = et; dup[6][1] = Q(num); dup.insert(5, ['hide', 'yes']) if False else None
    unit.append(dup)


def load_symbol(key):
    nick, name = key.split(':', 1)
    if key == 'bridge:SY6280AAC':
        return SY6280, lib.pins(SY6280), lib.bbox(SY6280)
    if key == 'bridge:TPS25751S':
        return TPS25751S, lib.pins(TPS25751S), lib.bbox(TPS25751S)
    if nick == 'ref':
        sym, pins, bb = lib.load(design.REF_LIB, name, 'bridge')
        new = 'MIMXRT1062CVL5B'
        sym[1] = Q('bridge:' + new)
        lib._rename_units(sym, name, new)
        return sym, pins, bb
    return lib.load(lib.STOCK + nick + '.kicad_sym', name, nick)


SYMS = {}


def sym_of(key):
    if key not in SYMS:
        SYMS[key] = load_symbol(key)
    return SYMS[key]


def lib_id(key):
    return 'bridge:MIMXRT1062CVL5B' if key.startswith('ref:') else key


def pin_net(part, pin):
    for k, net in part['nets'].items():
        if k == pin['num'] or k == pin['name']:
            return net
    for k, net in part['nets'].items():
        if k in (pin['num'], pin['name']):
            continue
        if any(ch in k for ch in '^$|\\') or len(k) > 2:
            try:
                if re.search(k, pin['name']):
                    return net
            except re.error:
                pass
    return None


def label_len(net):
    return len(net) * 1.05 + 3


items = []
refcount = {}
bom = []


def place(part, x, y):
    sym, pins, bb = sym_of(part['sym'])
    pre = part['prefix']
    refcount[pre] = refcount.get(pre, 0) + 1
    ref = '%s%d' % (pre, refcount[pre])
    part['ref'] = ref
    hide_val = pre == '#FLG'
    sides = {p['a'] for p in pins if pin_net(part, p)}
    if 270 not in sides and len(pins) > 3:
        tx, ty, ty2, ty3 = x + bb[0], y - bb[3] - 4.2, y - bb[3] - 1.8, y - bb[3] - 6.4
    else:
        tx, ty, ty2, ty3 = x + bb[2] + 1.27, y - 1.27, y + 1.27, y + 3.6
    props = [
        ['property', Q('Reference'), Q(ref), ['at', tx, ty, 0],
         ['effects', ['font', ['size', 1.27, 1.27]], ['justify', 'left']]],
        ['property', Q('Value'), Q(part['value']), ['at', tx, ty2, 0],
         ['effects', ['font', ['size', 1.27, 1.27]], ['justify', 'left']] + ([['hide', 'yes']] if hide_val else [])],
        ['property', Q('Footprint'), Q(part['fp']), ['at', x, y, 0], ['effects', ['font', ['size', 1.27, 1.27]], ['hide', 'yes']]],
        ['property', Q('Datasheet'), Q(''), ['at', x, y, 0], ['effects', ['font', ['size', 1.27, 1.27]], ['hide', 'yes']]],
        ['property', Q('LCSC'), Q(part['lcsc']), ['at', x, y, 0], ['effects', ['font', ['size', 1.27, 1.27]], ['hide', 'yes']]],
        ['property', Q('Fit'), Q(part['fit']), ['at', tx, ty3, 0],
         ['effects', ['font', ['size', 1.0, 1.0], ['italic', 'yes']], ['justify', 'left']] + ([['hide', 'yes']] if part['fit'] == 'all' else [])],
    ]
    inst = ['symbol', ['lib_id', Q(lib_id(part['sym']))], ['at', x, y, 0], ['unit', 1],
            ['exclude_from_sim', 'no'], ['in_bom', 'no' if pre in ('#FLG', 'TP') else 'yes'], ['on_board', 'no' if pre == '#FLG' else 'yes'],
            ['dnp', 'no'], ['uuid', uid()]] + props
    seen = set()
    for p in pins:
        if p['num'] in seen:
            continue
        seen.add(p['num'])
        inst.append(['pin', Q(p['num']), ['uuid', uid()]])
    inst.append(['instances', ['project', Q(PROJECT), ['path', Q('/' + ROOT), ['reference', Q(ref)], ['unit', 1]]]])
    items.append(inst)
    for p in pins:
        net = pin_net(part, p)
        px, py = x + p['x'], y - p['y']
        if not net:
            if pre != '#FLG':
                items.append(['no_connect', ['at', px, py], ['uuid', uid()]])
            continue
        a = p['a']
        dx = {0: -1, 180: 1, 90: 0, 270: 0}[a]
        dy = {0: 0, 180: 0, 90: 1, 270: -1}[a]
        ex, ey = px + dx * STUB, py + dy * STUB
        items.append(['wire', ['pts', ['xy', px, py], ['xy', ex, ey]], ['stroke', ['width', 0], ['type', 'default']], ['uuid', uid()]])
        la = (a + 180) % 360
        just = 'left' if la in (0, 90) else 'right'
        items.append(['label', Q(net), ['at', ex, ey, la], ['fields_autoplaced', 'yes'],
                      ['effects', ['font', ['size', 1.27, 1.27]], ['justify', just, 'bottom']], ['uuid', uid()]])
    bom.append(part)


def extents(part):
    """Space a part needs around its origin: (left, top, right, bottom) in sheet coords."""
    sym, pins, bb = sym_of(part['sym'])
    l, r = -bb[0], bb[2]
    t, b = bb[3], -bb[1]
    for p in pins:
        net = pin_net(part, p) or ''
        ll = STUB + (label_len(net) if net else 1)
        if p['a'] == 0:
            l = max(l, -p['x'] + ll)
        elif p['a'] == 180:
            r = max(r, p['x'] + ll)
        elif p['a'] == 90:
            b = max(b, -p['y'] + ll)
        elif p['a'] == 270:
            t = max(t, p['y'] + ll)
    big = len(pins) > 3 and not any(p['a'] == 270 for p in pins if pin_net(part, p))
    return l, t + (8 if big else 2.5), r + (3 if big else 12), b + 4


def text(s, x, y, size=1.6, bold=False):
    eff = ['effects', ['font', ['size', size, size]] + ([['bold', 'yes']] if bold else []), ['justify', 'left', 'bottom']]
    items.append(['text', Q(s), ['exclude_from_sim', 'no'], ['at', x, y, 0], eff, ['uuid', uid()]])


def rect(x0, y0, x1, y1):
    items.append(['rectangle', ['start', x0, y0], ['end', x1, y1], ['stroke', ['width', 0.2], ['type', 'dash']],
                  ['fill', ['type', 'none']], ['uuid', uid()]])


BLOCKS = [  # name, title, x, y, width
    ('mcu', 'MCU', 20, 34, 168),
    ('mcu_dec', 'MCU supplies', 203, 34, 195),
    ('boot', 'Reset, boot, LED, test points', 203, 0, 195),
    ('mem', 'Flash, clocks, I2C', 203, 0, 195),
    ('power', 'iPad port + power', 412, 34, 200),
    ('host', 'Controller side', 412, 0, 200),
    ('ports', 'Controller socket', 412, 0, 200),
    ('pd', 'USB PD charging', 626, 34, 200),
]
NOTE = dict(design.NOTES)


def layout():
    col_bottom = {}
    for name, title, bx, by, bw in BLOCKS:
        if by == 0:
            by = col_bottom[bx] + 18
        parts = [p for p in design.PARTS if p['block'] == name]
        text(title, bx, by - 6, 2.5, True)
        if name in NOTE:
            # wrap the note
            words, line, yy = NOTE[name].split(), '', by - 1.5
            lines = []
            for w in words:
                if len(line) + len(w) > bw / 1.35:
                    lines.append(line); line = ''
                line += w + ' '
            lines.append(line)
            for ln in lines:
                text(ln.strip(), bx, yy, 1.4)
                yy += 2.2
            cy0 = yy + 3
        else:
            cy0 = by + 3
        cx, cy, rowh = bx, cy0, 0
        for p in parts:
            l, t, r, b = extents(p)
            if cx + l + r > bx + bw and cx > bx:
                cx, cy, rowh = bx, cy + rowh, 0
            ox, oy = snap(cx + l), snap(cy + t)
            place(p, ox, oy)
            cx = ox + r
            rowh = max(rowh, t + b)
        bottom = cy + rowh
        rect(bx - 3, by - 10, bx + bw + 2, bottom + 2)
        col_bottom[bx] = bottom
        print(f'{name}: bottom {bottom:.0f}', file=sys.stderr)


layout()
text(NOTE['title'], 20, 12, 4, True)
text('Fit legend: no tag = every version; simple = 5 V input version; pd = USB PD version; direct = no hub; hub = hub version.', 20, 18, 1.8)

lib_syms = ['lib_symbols'] + [SYMS[k][0] for k in SYMS]
doc = ['kicad_sch', ['version', 20231120], ['generator', Q('eeschema')], ['generator_version', Q('8.0')],
       ['uuid', Q(ROOT)], ['paper', Q('A1')],
       ['title_block', ['title', Q('Fades bridge board')], ['rev', Q('0.1 draft')],
        ['comment', 1, Q('Schematic base: jenschr/Teensy-4.1-example (MIT)')]],
       lib_syms] + items + [['sheet_instances', ['path', Q('/'), ['page', Q('1')]]]]
open(OUT, 'w').write(dump(doc) + '\n')

import csv
with open(OUT.rsplit('.', 1)[0] + '-parts.csv', 'w', newline='') as f:
    w = csv.writer(f)
    w.writerow(['ref', 'value', 'footprint', 'lcsc', 'fit', 'note'])
    for p in bom:
        if p['prefix'] == '#FLG':
            continue
        w.writerow([p['ref'], p['value'], p['fp'], p['lcsc'], p['fit'], p['note']])
print('parts', len(bom), file=sys.stderr)

import os
import libfiles
libfiles.write(os.path.dirname(OUT), [SYMS[k][0] for k in SYMS if lib_id(k).startswith('bridge:')])
