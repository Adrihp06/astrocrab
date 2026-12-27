"""Separate changes in allocation cost from time spent on conversion.

python3 -I faults.py RUN_DIR > faults.csv
RUN_DIR is the output of matrix.py. Use only 4096² images whose final float32
array is a fresh 64 MiB vector. An external gzip stream needs another large
buffer, so it is ineligible. Counts are minor page faults, not page sizes.
The inclusive "all" rows always describe ALL subsequent reads, even when the
mix of memory conditions differs between the two variants.
"""

import csv
from pathlib import Path
import statistics
import sys


def stratum(faults):
    if faults < 1536:
        return "low"
    if faults < 15000:
        return "mixed"
    return "high"


def describe(rows):
    if not rows:
        return (0, "", "", "", "")
    ms = [int(r["wall_ns"]) / 1e6 for r in rows]
    median = statistics.median(ms)
    return (
        len(rows),
        statistics.median([int(r["minflt"]) for r in rows]),
        round(median, 5),
        round(statistics.median(abs(t - median) for t in ms), 5),
        round(statistics.quantiles(ms, n=100, method="inclusive")[94], 5) if len(ms) > 1 else "",
    )


def main(folder):
    w = csv.writer(sys.stdout, lineterminator="\n")
    stats = ["n", "faults_p50", "p50_ms", "mad_ms", "p95_ms"]
    w.writerow(["image", "faults", *(f"{v}_{s}" for v in ("ref", "cand") for s in stats)])
    count = 0
    for p in sorted(folder.glob("full-s_*.fits*.csv")):
        if p.name.endswith(".gz.csv"):
            continue
        with p.open() as f:
            rows = [r for r in csv.DictReader(f) if int(r["rep"]) > 0]
        if not rows:
            raise ValueError(f"{p} has no subsequent reads")
        for group in ("all", "low", "mixed", "high"):
            subset = [r for r in rows if group == "all" or stratum(int(r["minflt"])) == group]
            a, b = (describe([r for r in subset if r["variant"] == v]) for v in "AB")
            if a[0] + b[0]:
                w.writerow([p.name[5:-4], group, *a, *b])
                count += 1
    if not count:
        raise ValueError("No matching runs")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
