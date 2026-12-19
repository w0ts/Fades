"""Minimal KiCad S-expression reader/writer."""
import re

class Q(str):
    """A quoted string atom."""

_TOK = re.compile(r'\s*(?:(\()|(\))|"((?:[^"\\]|\\.)*)"|([^\s()"]+))', re.S)


def parse(text):
    stack, cur = [], []
    pos = 0
    while True:
        m = _TOK.match(text, pos)
        if not m or m.end() == pos:
            break
        pos = m.end()
        if m.group(1):
            stack.append(cur)
            cur = []
        elif m.group(2):
            done = cur
            cur = stack.pop()
            cur.append(done)
        elif m.group(3) is not None:
            cur.append(Q(m.group(3).replace('\\"', '"').replace('\\\\', '\\')))
        else:
            cur.append(m.group(4))
    return cur[0] if len(cur) == 1 else cur


def _atom(a):
    if isinstance(a, Q):
        return '"' + a.replace('\\', '\\\\').replace('"', '\\"').replace('\n', '\\n') + '"'
    if isinstance(a, float):
        s = ('%.4f' % a).rstrip('0').rstrip('.')
        return '0' if s in ('-0', '') else s
    return str(a)


def dump(node, ind=0):
    if not isinstance(node, list):
        return _atom(node)
    simple = all(not isinstance(c, list) for c in node)
    if simple or len(_flat(node)) < 90 and sum(isinstance(c, list) for c in node) <= 2:
        return _flat(node)
    pad = '\t' * (ind + 1)
    head = [_atom(c) for c in node[:1]]
    out = '(' + ' '.join(head)
    for c in node[1:]:
        if isinstance(c, list):
            out += '\n' + pad + dump(c, ind + 1)
        else:
            out += ' ' + _atom(c)
    return out + '\n' + '\t' * ind + ')'


def _flat(node):
    if not isinstance(node, list):
        return _atom(node)
    return '(' + ' '.join(_flat(c) for c in node) + ')'


def find(node, key):
    return [c for c in node if isinstance(c, list) and c and c[0] == key]


def first(node, key):
    r = find(node, key)
    return r[0] if r else None
