"""Markdown tables from results/single_core/*.csv: one table per case, median / p95 / MAD (ms), RSS peak and validation.
usage: python -I single_core_table.py RESULTS_DIR > single_core.md"""
import csv
import glob
import os
import sys

d = sys.argv[1]
for kind in ("full", "center"):
    files = sorted(glob.glob(os.path.join(d, kind + "_*.csv")))
    files = [f for f in files if not f.endswith("_samples.csv")]
    for f in files:
        rows = list(csv.DictReader(open(f)))
        if not rows:
            continue
        case = rows[0]["case"]
        mp = os.path.join(d, "memory_" + case + ".csv")
        mem = {r["config"]: r for r in csv.DictReader(open(mp))} if kind == "full" and os.path.exists(mp) else {}
        print("\n### %s, %s (one logical CPU, f32 physical values, load average %s)\n" % (case, "whole image" if kind == "full" else "central 256x256", rows[0]["load1"]))
        print("| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |\n|---|---|---|---|---|---|---|")
        ok = [r for r in rows if r["median_ms"]]
        ok.sort(key=lambda r: float(r["median_ms"]))
        for r in ok:
            m = mem.get(r["config"])
            print("| %s | %s | %s | %s | %s | %s | %s |" % (r["config"], r["validated"], r["n"], r["median_ms"], r["p95_ms"], r["mad_ms"], ("%s (%s+%s)" % (m["peak_mib"], m["base_mib"], m["extra_mib"])) if m else ""))
        out = [r for r in rows if not r["median_ms"]]
        if out:
            print("\nNot ranked in this case: " + "; ".join("%s: %s%s" % (r["config"], r["validated"], (" (" + r["note"] + ")") if r["note"] else "") for r in out))
