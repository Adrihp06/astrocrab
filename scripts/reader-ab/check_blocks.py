"""Validate raw matrix records and check the effect of omitting any one block.

python3 -I scripts/reader-ab/check_blocks.py RUN_DIR > sensitivity.csv
The extremes are descriptive ranges across omissions. They do not estimate
confidence limits. Always publish the all-block comparison alongside them.
"""

import csv
import json
from pathlib import Path
import statistics
import sys


def effect(rows, omit):
    def stats(mark):
        times = [
            int(r["wall_ns"])
            for r in rows
            if r["variant"] == mark and int(r["block"]) != omit and int(r["rep"]) > 0
        ]
        return statistics.median(times), statistics.quantiles(times, n=100, method="inclusive")[94]

    a, b = stats("A"), stats("B")
    return [100 * (y / x - 1) for x, y in zip(a, b)]


def check(folder, blocks, reps, mode, name):
    with (folder / f"{mode}-{name}.csv").open() as f:
        rows = list(csv.DictReader(f))
    if len(rows) != blocks * 4 * reps or len({r["sumbits"] for r in rows}) != 1:
        raise ValueError(f"{name} has missing measurements or different pixel samples")
    for n, row in enumerate(rows):
        proc, rep = divmod(n, reps)
        block, order = divmod(proc, 4)
        variant = ("BAAB" if block % 2 else "ABBA")[order]
        if (
            [int(row[k]) for k in ("block", "proc", "rep")] != [block, order, rep]
            or row["variant"] != variant
            or int(row["wall_ns"]) <= 0
            or int(row["vmhwm_kib"]) <= 0
        ):
            raise ValueError(f"{name} has a missing or misordered observation at row {n + 2}")
    medians, tails = zip(*(effect(rows, i) for i in range(blocks)))
    p50, p95 = effect(rows, None)
    values = (p50, min(medians), max(medians), p95, min(tails), max(tails))
    return [name, mode, blocks, *(round(x, 2) for x in values)]


def main(folder):
    run = json.loads((folder / "run.json").read_text())
    if min(run["blocks"], run["reps"]) < 2:
        raise ValueError("need at least two blocks and at least one subsequent read per process")
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(
        ["image", "mode", "blocks"]
        + [f"{q}_delta_pct_{k}" for q in ["p50", "p95"] for k in ["all", "omit_min", "omit_max"]]
    )
    for mode in run["modes"]:
        for name in sorted(run["inputs"]):
            writer.writerow(check(folder, run["blocks"], run["reps"], mode, name))


if __name__ == "__main__":
    main(Path(sys.argv[1]))
