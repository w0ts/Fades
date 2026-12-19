"""Write the board's own symbol/footprint libraries and lib tables."""
import json
import os
from sexp import Q, dump

ROWS = 'ABCDEFGHJKLMNP'  # 14 rows, no I/O


def bga_footprint(pitch=0.65, body=10.0, pad=0.30):
    name = 'LFBGA-196_10x10mm_Layout14x14_P0.65mm'
    half = (len(ROWS) - 1) * pitch / 2
    fp = ['footprint', Q(name), ['version', 20240108], ['generator', Q('fades-bridge')], ['layer', Q('F.Cu')],
          ['descr', Q('NXP LFBGA196 10x10 mm, 0.65 mm pitch (MIMXRT1062CVL5B). Pad size TO CHECK with NXP land pattern.')],
          ['attr', 'smd'],
          ['property', Q('Reference'), Q('REF**'), ['at', 0, -body / 2 - 1.5, 0], ['layer', Q('F.SilkS')],
           ['effects', ['font', ['size', 1, 1], ['thickness', 0.15]]]],
          ['property', Q('Value'), Q(name), ['at', 0, body / 2 + 1.5, 0], ['layer', Q('F.Fab')],
           ['effects', ['font', ['size', 1, 1], ['thickness', 0.15]]]]]
    h = body / 2
    for (x0, y0, x1, y1) in ((-h, -h, h, -h), (h, -h, h, h), (h, h, -h, h), (-h, h, -h, -h)):
        fp.append(['fp_line', ['start', x0, y0], ['end', x1, y1], ['stroke', ['width', 0.1], ['type', 'solid']], ['layer', Q('F.Fab')]])
    c = h + 0.5
    for (x0, y0, x1, y1) in ((-c, -c, c, -c), (c, -c, c, c), (c, c, -c, c), (-c, c, -c, -c)):
        fp.append(['fp_line', ['start', x0, y0], ['end', x1, y1], ['stroke', ['width', 0.05], ['type', 'solid']], ['layer', Q('F.CrtYd')]])
    s = h + 0.15
    fp.append(['fp_line', ['start', -s, -s + 1], ['end', -s, -s], ['stroke', ['width', 0.12], ['type', 'solid']], ['layer', Q('F.SilkS')]])
    fp.append(['fp_line', ['start', -s, -s], ['end', -s + 1, -s], ['stroke', ['width', 0.12], ['type', 'solid']], ['layer', Q('F.SilkS')]])
    for r, row in enumerate(ROWS):
        for col in range(1, 15):
            x = -half + (col - 1) * pitch
            y = -half + r * pitch
            fp.append(['pad', Q('%s%d' % (row, col)), 'smd', 'circle', ['at', round(x, 4), round(y, 4)],
                       ['size', pad, pad], ['layers', Q('F.Cu'), Q('F.Paste'), Q('F.Mask')]])
    return name, fp


def write(outdir, symbols):
    os.makedirs(os.path.join(outdir, 'bridge.pretty'), exist_ok=True)
    name, fp = bga_footprint()
    open(os.path.join(outdir, 'bridge.pretty', name + '.kicad_mod'), 'w').write(dump(fp) + '\n')
    lib = ['kicad_symbol_lib', ['version', 20231120], ['generator', Q('fades-bridge')]]
    for s in symbols:
        s = list(s)
        s[1] = Q(s[1].split(':', 1)[1])
        lib.append(s)
    open(os.path.join(outdir, 'bridge.kicad_sym'), 'w').write(dump(lib) + '\n')
    open(os.path.join(outdir, 'sym-lib-table'), 'w').write(
        '(sym_lib_table\n  (version 7)\n  (lib (name "bridge")(type "KiCad")(uri "${KIPRJMOD}/bridge.kicad_sym")(options "")(descr "Fades bridge board"))\n)\n')
    open(os.path.join(outdir, 'fp-lib-table'), 'w').write(
        '(fp_lib_table\n  (version 7)\n  (lib (name "bridge")(type "KiCad")(uri "${KIPRJMOD}/bridge.pretty")(options "")(descr "Fades bridge board"))\n)\n')
    pro = os.path.join(outdir, 'bridge.kicad_pro')
    if not os.path.exists(pro):
        json.dump({'meta': {'filename': 'bridge.kicad_pro', 'version': 1}}, open(pro, 'w'), indent=2)
