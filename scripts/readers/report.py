#!/usr/bin/env python3
"""Markdown tables from the CSV files of the readers study.  python report.py RESULTS_DIR > tables.md

Rules that decide what is ranked (the same ones are in docs/readers.md):
  * a reader is ranked in a case only if its pixels were EXACT (or within 1 ulp) against the independent truth;
  * a reader that does not support a case is left out of that case (never shown as slow, never as zero);
  * two readers are a "tie" when their medians are within 5% or within 2 MAD of each other.
"""
import csv
import json
import os
import sys
from collections import defaultdict

R = sys.argv[1]
GOOD = ("exact", "exact (sign of zero differs)", "within 1 ulp")


def rd(name):
    p = os.path.join(R, name)
    return list(csv.DictReader(open(p))) if os.path.exists(p) else []


def f(x, nd=1):
    try:
        return f"{float(x):.{nd}f}"
    except (TypeError, ValueError):
        return "–"


ver = rd("verify.csv")
sp = rd("speed.csv")
engines = list(dict.fromkeys(r["engine"] for r in ver)) if ver else []
SYM = {"exact": "✓", "exact (sign of zero differs)": "✓ᶻ", "within 1 ulp": "≈1", "close (error <= 2^-22 of the largest value)": "≈", "different": "✗", "unsupported": "–", "error": "E",
       "rejected": "R", "SILENT: read without error": "S!", "wrong size": "N!", "read (no truth)": "r", "": ""}


def matrix(op, dt, groups, title):
    rows = [r for r in ver if r["op"] == op and r["dtype"] == dt and r["group"] in groups]
    if not rows:
        return
    print(f"\n### {title}\n")
    print("| case | " + " | ".join(engines) + " |")
    print("|---|" + "---|" * len(engines))
    cases = list(dict.fromkeys(r["case"] for r in rows))
    for c in cases:
        cells = []
        for e in engines:
            m = [r for r in rows if r["case"] == c and r["engine"] == e]
            cells.append(SYM.get(m[0]["cls"], m[0]["cls"][:3]) if m else "")
        print(f"| {c} | " + " | ".join(cells) + " |")


def tally():
    print("\n### Summary by reader (all verification cases, all three reads)\n")
    print("| reader | exact | within 1 ulp | close | different | unsupported | error | wrong size | silent on damaged file |")
    print("|---|--:|--:|--:|--:|--:|--:|--:|--:|")
    for e in engines:
        rs = [r for r in ver if r["engine"] == e and r["expect"] in ("ok", "reject", "no_pixels")]
        def n(*names):
            return sum(1 for r in rs if r["cls"] in names)
        print(f"| {e} | {n('exact', 'exact (sign of zero differs)')} | {n('within 1 ulp')} | {n('close (error <= 2^-22 of the largest value)')} | {n('different')} | {n('unsupported')} | {n('error')} | {n('wrong size')} | {n('SILENT: read without error')} |")


def speed_tables(ops=("full", "center", "header"), groups=None):
    good = {(r["case"], r["engine"]) for r in ver if r["op"] == "full" and r["dtype"] == "f32" and r["cls"] in GOOD}
    gooc = {(r["case"], r["engine"]) for r in ver if r["op"] == "center" and r["dtype"] == "f32" and r["cls"] in GOOD}
    by = defaultdict(dict)
    for r in sp:
        by[(r["op"], r["case"])][r["engine"]] = r
    for op in ops:
        cases = [c for (o, c) in by if o == op]
        if not cases:
            continue
        print(f"\n### Speed: {op}\n")
        print("Median ms (p95 in brackets). `*` = best of the ranked readers, `~` = tied with the best, `†` = not ranked (pixels not equivalent to the truth). Blank = unsupported or not run.\n")
        print("| case | " + " | ".join(engines) + " |")
        print("|---|" + "--:|" * len(engines))
        for c in sorted(set(cases)):
            row = by[(op, c)]
            ok = gooc if op == "center" else good
            ranked = {e: float(row[e]["median"]) for e in row if (c, e) in ok or op == "header"}
            best = min(ranked.values()) if ranked else None
            cells = []
            for e in engines:
                if e not in row:
                    cells.append("")
                    continue
                med, p95, mad = float(row[e]["median"]), float(row[e]["p95"]), float(row[e]["mad"])
                mark = ""
                if e not in ranked:
                    mark = "†"
                elif best is not None and med == best:
                    mark = "*"
                elif best is not None:
                    bm = min(ranked, key=ranked.get)
                    if med <= best * 1.05 or med - best <= 2 * (mad + float(row[bm]["mad"])):
                        mark = "~"
                cells.append(f"{f(med, 2 if med < 10 else 1)} ({f(p95, 2 if p95 < 10 else 1)}){mark}")
            print(f"| {c} | " + " | ".join(cells) + " |")


def other(name, title, cols):
    rows = rd(name)
    if not rows:
        return
    print(f"\n### {title}\n")
    print("| " + " | ".join(cols) + " |")
    print("|" + "---|" * len(cols))
    for r in rows:
        print("| " + " | ".join(str(r.get(c, "")) for c in cols) + " |")


if __name__ == "__main__":
    tally()
    matrix("full", "f32", {"conf"}, "Conformance, whole image to f32 (✓ exact · ≈ close · ✗ different · – unsupported · E error · R rejected · S! silent on a damaged file)")
    matrix("full", "f64", {"conf"}, "Conformance, whole image to f64 (native precision)")
    matrix("center", "f32", {"conf"}, "Conformance, central crop to f32")
    matrix("full", "f32", {"speed", "real", "nasa"}, "Speed, real and NASA files: pixels checked, whole image to f32")
    speed_tables()
    other("memory.csv", "Peak resident memory (isolated process)", ["case", "engine", "rss_header_mb", "rss_full_mb", "rss_delta_mb", "cpu_full_s"])
    other("process.csv", "Whole process (start-up included)", ["case", "engine", "op", "n", "wall_median_ms", "wall_p95_ms", "cpu_median_ms", "rss_median_mb"])
    other("cli.csv", "Astrocrab command line", ["case", "threads", "status", "reading_median_ms", "reading_p95_ms", "process_median_ms", "n"])
