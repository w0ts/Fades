"""Load symbols from KiCad libraries, flatten 'extends', report pins and size."""
import copy
import re
from sexp import Q, parse, find, first

STOCK = '/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/'
_cache = {}


def _block(text, name):
    m = re.search(r'\(symbol "(?:[^":]*:)?%s"\s' % re.escape(name), text)
    if not m:
        raise KeyError(name)
    i, depth = m.start(), 0
    for j in range(i, len(text)):
        ch = text[j]
        if ch == '"':
            # skip string
            k = j + 1
            while text[k] != '"':
                k += 2 if text[k] == '\\' else 1
            continue
        if ch == '(':
            depth += 1
        elif ch == ')':
            depth -= 1
            if depth == 0:
                return text[i:j + 1]
    raise ValueError(name)


def _text(path):
    if path not in _cache:
        _cache[path] = open(path).read()
    return _cache[path]


def _rename_units(sym, old, new):
    for c in find(sym, 'symbol'):
        if c[1].startswith(old + '_'):
            c[1] = Q(new + c[1][len(old):])


def load(path, name, lib_nick):
    text = _text(path)
    sym = parse(_block(text, name))
    ext = first(sym, 'extends')
    if ext:
        base = load(path, ext[1], lib_nick)[0]
        merged = [x for x in copy.deepcopy(base) if not (isinstance(x, list) and x and x[0] == 'property')]
        merged[1] = Q(name)
        props = find(sym, 'property')
        # insert derived properties after the header atoms
        idx = next(i for i, x in enumerate(merged) if isinstance(x, list) and x[0] == 'symbol')
        merged[idx:idx] = props
        base_short = base[1].split(':', 1)[1]
        _rename_units(merged, base_short, name)
        sym = merged
    else:
        sym = copy.deepcopy(sym)
        short = sym[1].split(':', 1)[-1]
        if short != name:
            _rename_units(sym, short, name)
    sym[1] = Q(lib_nick + ':' + name)
    return sym, pins(sym), bbox(sym)


def pins(sym):
    out = []
    for unit in find(sym, 'symbol'):
        m = re.match(r'.*_(\d+)_(\d+)$', unit[1])
        if m and m.group(1) not in ('0', '1'):
            continue
        for p in find(unit, 'pin'):
            at = first(p, 'at')
            name = first(p, 'name')[1]
            num = first(p, 'number')[1]
            out.append(dict(name=str(name), num=str(num), x=float(at[1]), y=float(at[2]),
                            a=int(float(at[3])) if len(at) > 3 else 0, etype=p[1]))
    return out


def bbox(sym):
    xs, ys = [], []
    for unit in find(sym, 'symbol'):
        for p in find(unit, 'pin'):
            at = first(p, 'at')
            xs.append(float(at[1])); ys.append(float(at[2]))
        for kind in ('rectangle',):
            for r in find(unit, kind):
                for k in ('start', 'end'):
                    v = first(r, k)
                    xs.append(float(v[1])); ys.append(float(v[2]))
        for pl in find(unit, 'polyline'):
            for xy in find(first(pl, 'pts'), 'xy'):
                xs.append(float(xy[1])); ys.append(float(xy[2]))
    if not xs:
        return (-2.54, -2.54, 2.54, 2.54)
    return (min(xs), min(ys), max(xs), max(ys))


def box_symbol(lib_nick, name, ref, left, right, width=15.24, footprint=''):
    """A plain box symbol: left/right are lists of (num, name, etype)."""
    n = max(len(left), len(right))
    h = (n + 1) * 2.54
    top = h / 2
    top = round(top / 2.54) * 2.54
    body = [Q('dummy')]
    unit = ['symbol', Q(name + '_0_1'),
            ['rectangle', ['start', -width / 2, top], ['end', width / 2, top - h],
             ['stroke', ['width', 0.254], ['type', 'default']], ['fill', ['type', 'background']]]]
    pins_u = ['symbol', Q(name + '_1_1')]
    for side, items in (('L', left), ('R', right)):
        for i, (num, pname, et) in enumerate(items):
            y = top - 2.54 * (i + 1)
            x = -width / 2 - 2.54 if side == 'L' else width / 2 + 2.54
            a = 0 if side == 'L' else 180
            pins_u.append(['pin', et, 'line', ['at', x, y, a], ['length', 2.54],
                           ['name', Q(pname), ['effects', ['font', ['size', 1.27, 1.27]]]],
                           ['number', Q(num), ['effects', ['font', ['size', 1.27, 1.27]]]]])
    sym = ['symbol', Q(lib_nick + ':' + name), ['pin_names', ['offset', 1.016]],
           ['exclude_from_sim', 'no'], ['in_bom', 'yes'], ['on_board', 'yes'],
           _prop('Reference', ref, 0, top + 1.27),
           _prop('Value', name, 0, top - h - 1.27),
           _prop('Footprint', footprint, 0, 0, hide=True),
           _prop('Datasheet', '', 0, 0, hide=True),
           unit, pins_u]
    return sym


def _prop(k, v, x, y, hide=False):
    eff = ['effects', ['font', ['size', 1.27, 1.27]]]
    if hide:
        eff.append(['hide', 'yes'])
    return ['property', Q(k), Q(v), ['at', x, y, 0], eff]
