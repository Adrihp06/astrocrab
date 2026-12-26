#!/usr/bin/env python3
"""Completeness and contamination of `astrocrab compare` on simulated pairs, through the command line only.

  compare_examples.py DIR --nulls 30          # makes DIR/nulls/{reference,science}_NN.fits (no transient, own noise/seeing)
  compare_validate.py DIR [--binary PATH] [--per-pair 12] [--threshold 5]

For every null pair: the residuals at the threshold with no injection (contamination: positive and negative), and a run with
`--inject-random N --seed K --inject-snr 3,60`, from which the injected and recovered fake stars by signal-to-noise bin are
read, with the flux ratio and the spurious residuals. The truth (what was injected) comes from the program's own simulated
report, which says where and how bright; the scripts that made the images knew nothing of the fake stars.
Writes DIR/validation.json and prints a table."""
import json, subprocess, sys, os, glob, statistics as st, time

args = sys.argv[1:]
if not args:
    sys.exit(__doc__)
d = os.path.abspath(args[0])
b = args[args.index("--binary") + 1] if "--binary" in args else os.environ.get("ASTROCRAB", "astrocrab")
per = int(args[args.index("--per-pair") + 1]) if "--per-pair" in args else 12
thr = args[args.index("--threshold") + 1] if "--threshold" in args else "5"
pairs = sorted(zip(sorted(glob.glob(d + "/nulls/science_*.fits")), sorted(glob.glob(d + "/nulls/reference_*.fits"))))
if not pairs:
    sys.exit("no pairs: run compare_examples.py DIR --nulls 30")

def run(extra, sci, ref):
    t = time.perf_counter()
    p = subprocess.run([b, "compare", sci, ref, "--json", "--threshold", thr] + extra, capture_output=True, text=True)
    return p.returncode, (json.loads(p.stdout) if p.stdout.strip().startswith("{") else None), time.perf_counter() - t

pos = neg = 0
exits = {}
tot_inj = tot_found = 0
bins = {}
ratios, pulls, spurious, times = [], [], 0, []
rows = []
for k, (sci, ref) in enumerate(pairs):
    code, doc, t = run([], sci, ref)
    exits[code] = exits.get(code, 0) + 1
    times.append(t)
    if not doc or "residuals" not in doc:
        rows.append({"pair": os.path.basename(sci), "exit": code, "note": "no result"})
        continue
    r = doc["residuals"]
    pos += r["positive"]; neg += r["negative"]
    code, doc, t = run(["--inject-random", str(per), "--seed", str(k + 1), "--inject-snr", "3,60"], sci, ref)
    times.append(t)
    inj = (doc or {}).get("injection")
    if not inj:
        continue
    tot_inj += inj["injected"]; tot_found += inj["found"]
    for bn in inj["completeness_by_snr"]:
        key = (bn["snr_from"], bn["snr_to"])
        a = bins.setdefault(key, [0, 0])
        a[0] += bn["injected"]; a[1] += bn["found"]
    if inj.get("flux_ratio_recovered_over_injected", {}).get("median") is not None:
        ratios.append(inj["flux_ratio_recovered_over_injected"]["median"])
    spurious += inj["spurious_residuals_not_injected_and_not_in_baseline"]
out = {
    "pairs": len(pairs), "threshold_sigma": float(thr),
    "null_pairs_residuals_positive": pos, "null_pairs_residuals_negative": neg,
    "injected": tot_inj, "found": tot_found, "completeness": tot_found / max(tot_inj, 1),
    "completeness_by_snr": [{"snr_from": k[0], "snr_to": k[1], "injected": v[0], "found": v[1], "completeness": v[1] / max(v[0], 1)} for k, v in sorted(bins.items(), key=lambda kv: kv[0][0])],
    "median_flux_ratio_recovered_over_injected_per_run": st.median(ratios) if ratios else None,
    "spurious_residuals_in_injected_runs": spurious,
    "exit_codes_null_pairs": exits,
    "median_seconds_per_run": st.median(times),
}
open(d + "/validation.json", "w").write(json.dumps(out, indent=2))
print(json.dumps(out, indent=2))
