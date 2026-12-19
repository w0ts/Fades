"""Price every version of the bridge board from bridge-parts.csv, preferring JLC basic parts."""
import csv, json, re, sys, os, subprocess, collections, urllib.parse
HERE = os.path.dirname(__file__)
CACHE = os.path.join(HERE, 'cache.json')
cache = json.load(open(CACHE)) if os.path.exists(CACHE) else {}
API = 'https://jlcsearch.tscircuit.com'

def get(url):
    if url not in cache:
        out = subprocess.run(['curl', '-s', '-m', '25', url], capture_output=True, text=True).stdout
        cache[url] = json.loads(out or '{}')
        json.dump(cache, open(CACHE, 'w'))
    return cache[url]

def pkg(fp):
    m = re.search(r'_(0201|0402|0603|0805|1206|1210)_', fp)
    return m.group(1) if m else None

def ohms(v):
    m = re.match(r'^([\d.]+)\s*([RkKM]?)([\d]*)', v)
    if not m: return None
    n = float(m.group(1)); u = m.group(2)
    if u == 'R' and m.group(3): n = float(f"{m.group(1)}.{m.group(3)}")
    return n * {'': 1, 'R': 1, 'k': 1e3, 'K': 1e3, 'M': 1e6}[u]

def farads(v):
    m = re.match(r'^([\d.]+)\s*(p|n|u|µ)F', v)
    if not m: return None
    return float(m.group(1)) * {'p': 1e-12, 'n': 1e-9, 'u': 1e-6, 'µ': 1e-6}[m.group(2)]

def volts(v):
    m = re.search(r'(\d+)V', v)
    return int(m.group(1)) if m else None

def pick(items, minv=None):
    ok = [c for c in items if c.get('is_basic') or c.get('is_preferred') or c.get('in_stock') or (c.get('stock') or 0) > 1000]
    ok = [c for c in ok if minv is None or (c.get('voltage_rating') or 0) >= minv]
    if not ok: return None
    ok.sort(key=lambda c: (not c.get('is_basic'), not c.get('is_preferred'), c.get('price1') or 9))
    return ok[0]

def passive(ref, value, fp):
    p = pkg(fp)
    if not p: return None
    if ref.startswith('R'):
        r = 0 if value.startswith('0R') else ohms(value)
        if r is None: r = 10000  # value still to set: cost it as a 10k
        return pick(get(f'{API}/resistors/list.json?resistance={int(round(r))}&package={p}').get('resistors', []))
    if ref.startswith('C'):
        f = farads(value)
        if f is None: return None
        v = volts(value) or (6.3 if p in ('0402', '0603') else 10)
        return pick(get(f'{API}/capacitors/list.json?capacitance={('%.12f' % f).rstrip('0')}&package={p}').get('capacitors', []), v)

def by_lcsc(code):
    num = int(code.lstrip('C'))
    d = get(f'{API}/components/list.json?search={num}').get('components', [])
    d = [c for c in d if c['lcsc'] == num] or d[:1]
    return d[0] if d else None

def price_at(c, qty):
    if 'price' in c and isinstance(c['price'], str):
        tiers = []
        for t in c['price'].split(','):
            rng, p = t.split(':'); lo = int(rng.split('-')[0]); tiers.append((lo, float(p)))
        best = tiers[0][1]
        for lo, p in tiers:
            if qty >= lo: best = p
        return best
    return c.get('price1') or 0

def cls(c):
    return 'basic' if c.get('is_basic') else ('preferred' if c.get('is_preferred') else 'extended')

rows = list(csv.DictReader(open(sys.argv[1])))
VARIANTS = {'simple + direct': {'simple', 'direct'}, 'PD + direct': {'pd', 'direct'},
            'simple + hub': {'simple', 'hub'}, 'PD + hub': {'pd', 'hub'}}
resolved = {}
missing = []
for r in rows:
    key = (r['ref'][0], r['value'], r['footprint'], r['lcsc'])
    if key in resolved: continue
    c = by_lcsc(r['lcsc']) if r['lcsc'] else passive(r['ref'], r['value'], r['footprint'])
    resolved[key] = c
    if not c: missing.append((r['ref'], r['value'], r['footprint']))
out = {}
for name, tags in VARIANTS.items():
    fitted = [r for r in rows if r['fit'] == 'all' or r['fit'] in tags]
    for qty in (10, 100, 1000):
        cost = 0; ext = set(); kinds = collections.Counter()
        for r in fitted:
            c = resolved[(r['ref'][0], r['value'], r['footprint'], r['lcsc'])]
            if not c: continue
            cost += price_at(c, qty)
            k = cls(c); kinds[k] += 1
            if k == 'extended': ext.add(c['lcsc'])
        out[(name, qty)] = (len(fitted), cost, len(ext), dict(kinds))
for (name, qty), (n, cost, ext, kinds) in out.items():
    print(f'{name:16s} x{qty:<5d} parts {n:3d}  parts ${cost:6.2f}/board  extended types {ext:2d}  {kinds}')
print('unresolved:', missing)
if len(sys.argv) > 2:
    with open(sys.argv[2], 'w', newline='') as f:
        w = csv.writer(f); w.writerow(['ref', 'value', 'footprint', 'fit', 'lcsc', 'mfr', 'class', 'stock', 'price@10', 'price@100'])
        for r in rows:
            c = resolved[(r['ref'][0], r['value'], r['footprint'], r['lcsc'])]
            if c: w.writerow([r['ref'], r['value'], r['footprint'], r['fit'], f"C{c['lcsc']}", c.get('mfr', ''), cls(c), c.get('stock'), price_at(c, 10), price_at(c, 100)])
            else: w.writerow([r['ref'], r['value'], r['footprint'], r['fit'], '', '', 'TO PICK', '', '', ''])
