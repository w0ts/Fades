"""fab/bridge-bom.csv (JLC's columns) from bridge-parts-priced.csv: one line per LCSC code; test points left out
(bare pads, nothing to place).

  python3 make_bom.py ../bridge-parts-priced.csv fab/bridge-bom.csv
"""
import csv
import re
import sys


def nat(ref):
    m = re.match(r"([A-Z]+)(\d+)", ref)
    return (m.group(1), int(m.group(2))) if m else (ref, 0)


def main():
    groups = {}
    with open(sys.argv[1]) as fh:
        for r in csv.DictReader(fh):
            if r["ref"].startswith("TP"):
                continue
            if not r["lcsc"]:
                sys.exit(f"no LCSC code for {r['ref']}")
            g = groups.setdefault(r["lcsc"], dict(refs=[], mfr=r["mfr"], value=r["value"], fp=r["footprint"].split(":")[-1]))
            g["refs"].append(r["ref"])
    with open(sys.argv[2], "w", newline="") as fh:
        w = csv.writer(fh)
        w.writerow(["Designator", "Quantity", "Manufacturer Part Number", "Value", "Footprint", "LCSC"])
        for code, g in sorted(groups.items(), key=lambda kv: nat(sorted(kv[1]["refs"], key=nat)[0])):
            refs = sorted(g["refs"], key=nat)
            w.writerow([",".join(refs), len(refs), g["mfr"], g["value"], g["fp"], code])
    print(f"{len(groups)} lines, {sum(len(g['refs']) for g in groups.values())} parts -> {sys.argv[2]}")


if __name__ == "__main__":
    main()
