#!/usr/bin/env python3 -I
"""Summary of run_ab.py output: per variant median/p95/p99/IQR/MAD, per-block medians and p95, cold (rep 0) apart,
CPU time, faults, context switches, paired block deltas. Nothing excluded.  usage: summary.py CSV [CSV...]"""
import csv, sys, statistics as st
def q(xs, p):
    xs = sorted(xs); k = (len(xs) - 1) * p; i = int(k); j = min(i + 1, len(xs) - 1)
    return xs[i] + (xs[j] - xs[i]) * (k - i)
for path in sys.argv[1:]:
    rows = list(csv.DictReader(open(path)))
    print(f"== {path}  ({len(rows)} reads)")
    for sel, name in ((lambda r: r["rep"] != "0", "warm (rep>=1)"), (lambda r: r["rep"] == "0", "cold (rep 0 of each process)")):
        print(f" -- {name}")
        for v in sorted({r["variant"] for r in rows}):
            rs = [r for r in rows if r["variant"] == v and sel(r)]
            w = [int(r["wall_ns"]) / 1e6 for r in rs]
            c = [int(r["cpu_ns"]) / 1e6 for r in rs]
            mad = st.median(abs(x - st.median(w)) for x in w)
            print(f"  {v}: n={len(w)} p50={q(w,.5):.3f} p95={q(w,.95):.3f} p99={q(w,.99):.3f} max={max(w):.2f} IQR={q(w,.75)-q(w,.25):.3f} MAD={mad:.3f} "
                  f"| cpu p50={q(c,.5):.3f} p95={q(c,.95):.3f} | minflt p50={q([int(r['minflt']) for r in rs],.5):.0f} "
                  f"vol={sum(int(r['vol_ctx']) for r in rs)} invol={sum(int(r['invol_ctx']) for r in rs)}")
            blocks = sorted({r["block"] for r in rs}, key=int)
            per = []
            for b in blocks:
                x = [int(r["wall_ns"]) / 1e6 for r in rs if r["variant"] == v and r["block"] == b]
                per.append((q(x, .5), q(x, .95)))
            print("     blocks p50: " + " ".join(f"{a:.2f}" for a, _ in per) + " | p95: " + " ".join(f"{b:.2f}" for _, b in per))
        vs = sorted({r["variant"] for r in rows})
        if len(vs) == 2 and sel(rows[0]) is not None:
            bl = sorted({r["block"] for r in rows}, key=int)
            d50, d95 = [], []
            for b in bl:
                xs = {v: [int(r["wall_ns"]) / 1e6 for r in rows if r["variant"] == v and r["block"] == b and sel(r)] for v in vs}
                if all(xs.values()):
                    d50.append(q(xs[vs[1]], .5) / q(xs[vs[0]], .5) - 1); d95.append(q(xs[vs[1]], .95) / q(xs[vs[0]], .95) - 1)
            if d50:
                print(f"  paired per-block B/A-1: p50 " + " ".join(f"{x*100:+.1f}%" for x in d50) + f"  (mean {st.mean(d50)*100:+.1f}%)  p95 " + " ".join(f"{x*100:+.1f}%" for x in d95) + f"  (mean {st.mean(d95)*100:+.1f}%)")
    hw = {}
    for r in rows:
        if r["vmhwm_kib"]: hw.setdefault(r["variant"], set()).add(int(r["vmhwm_kib"]))
    print("  VmHWM KiB per variant (max): " + ", ".join(f"{k}={max(v)}" for k, v in hw.items()))

# Page-size classes: a read with few minor faults got huge pages (THP) for its new vector; ~16k faults means 4 KiB pages.
print("== by page class (warm reads): few faults (<3000, huge pages or reused vector) vs many (>=10000, 4 KiB pages)")
for path in sys.argv[1:]:
    rows = [r for r in csv.DictReader(open(path)) if r["rep"] != "0"]
    for v in sorted({r["variant"] for r in rows}):
        for name, f in (("few", lambda r: int(r["minflt"]) < 3000), ("many", lambda r: int(r["minflt"]) >= 10000)):
            w = [int(r["wall_ns"]) / 1e6 for r in rows if r["variant"] == v and f(r)]
            if w:
                print(f"  {path} {v} {name}: n={len(w)} p50={q(w,.5):.2f} p95={q(w,.95):.2f} p99={q(w,.99):.2f}")
