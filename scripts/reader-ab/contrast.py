"""Repeat selected reader comparisons on the same 0.6.4 development fixtures.

Usage: python -I contrast.py WORK DATA NEW_RESULT_DIR --cpu 8 --match '...'
Use the working directory layout of scripts/readers/reproduce.sh. Rebuild the
Rust and C runners from this tree first. Reads release the previous array
before the next clock starts. Validate separately, including every pixel.
"""

import argparse
import csv
import os
from pathlib import Path
import random
import re
import statistics
import subprocess
import sys
import tempfile

import fitsio
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "readers"))
import fitsref
import threads_study as study

READERS = (
    "crabfits-api-1t",
    "fits-well-rayon-1",
    "cfitsio-debian",
    "gnuastro-lib",
    "astropy",
    "astropy-nomemmap",
)


def invoke(a, cfg, p, reps=1, warm=0, dump=None, rss=False):
    hdu = int(p.suffix == ".fz")
    args, env = study.command(
        str(a.work), "one", cfg, str(p), hdu, "full", "f32", reps, warm, None, str(dump) if dump else None
    )
    if args[:2] != ["taskset", "-c"]:
        raise ValueError("the reader must have a fixed CPU")
    args[2] = str(a.cpu)
    env["READERS_DROP"] = "1"
    if rss:
        args.insert(0, str(a.work / "bin" / "rsswrap"))
    result = subprocess.run(args, capture_output=True, text=True, env=env, timeout=180)
    report = study.json_line(result.stdout)
    if result.returncode or not report or report.get("status") != "ok":
        text = (report or {}).get("msg") or result.stderr or "no reader output"
        raise RuntimeError(text.replace(str(a.data) + "/", "").replace(str(a.work) + "/", "").strip()[:250])
    if len(report["times_ns"]) != reps:
        raise ValueError("incomplete timing result")
    if rss:
        return int(re.search(r"@@RSS (\d+)", result.stderr)[1])
    return report["times_ns"]


def validate(a, cfg, path, expected, dump):
    try:
        invoke(a, cfg, path, dump=dump)
        values = np.fromfile(dump, dtype="<f4")
    finally:
        dump.unlink(missing_ok=True)
    if len(values) != expected.size:
        raise RuntimeError(f"received {len(values)} values, expected {expected.size}")
    mismatch = 0
    for start in range(0, len(values), 1 << 20):
        x, y = values[start : start + (1 << 20)], expected[start : start + (1 << 20)]
        mismatch += np.count_nonzero((x.view("<u4") != y.view("<u4")) & ~(np.isnan(x) & np.isnan(y)))
    if mismatch:
        raise RuntimeError(f"{mismatch} different float32 values")


def run_case(a, path, configs, summary, samples, folder):
    eligible = {}
    wanted = (
        (fitsio.read(str(path), ext=1) if path.suffix == ".fz" else fitsref.truth(path)).astype("<f4").ravel()
    )
    for reader, cfg in configs.items():
        try:
            validate(a, cfg, path, wanted, folder / "dump.bin")
        except RuntimeError as err:
            if reader == "crabfits-api-1t":
                raise
            summary.writerow([path.name, reader, "excluded", 0, "", "", "", "", "", str(err)])
            continue
        eligible[reader] = cfg
    del wanted
    rng = random.Random(67)
    times = {reader: [] for reader in eligible}
    loads = []
    for block in range(a.blocks):
        order = list(eligible)
        rng.shuffle(order)
        for reader in order:
            cfg = eligible[reader]
            load = round(os.getloadavg()[0], 2)
            loads.append(load)
            values = invoke(a, cfg, path, a.reps, 2)
            times[reader].extend(values)
            samples.writerows([path.name, reader, block, rep, ms, load] for rep, ms in enumerate(values))
    for reader, cfg in eligible.items():
        peaks = [invoke(a, cfg, path, rss=True) for _ in range(3)]
        wall = [x / 1e6 for x in times[reader]]
        summary.writerow(
            [
                path.name,
                reader,
                "exact",
                len(wall),
                round(statistics.median(wall), 4),
                round(statistics.quantiles(wall, n=100, method="inclusive")[94], 4),
                round(statistics.median(peaks) / 1024, 2),
                min(loads),
                max(loads),
                "",
            ]
        )
    print(path.name, len(eligible), "of", len(configs), "validated", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("work", "data", "result"):
        parser.add_argument(name, type=lambda v: Path(v).resolve())
    parser.add_argument("--cpu", type=int, required=True)
    parser.add_argument("--match", type=re.compile, default=".")
    parser.add_argument("--blocks", type=int, default=6)
    parser.add_argument("--reps", type=int, default=8)
    parser.add_argument("--only", nargs="+", choices=READERS, default=READERS)
    a = parser.parse_args()
    if a.cpu not in os.sched_getaffinity(0) or a.reps < 2 or a.blocks < 1:
        parser.error("Choose an available CPU, at least one block and two repetitions.")
    files = sorted(p for p in a.data.glob("*.fits*") if a.match.search(p.name) and p.is_file())
    if not files:
        parser.error("No input matched")
    cfg = study.configs(str(a.work), "one")
    configs = {k: cfg[k] for k in a.only}
    a.result.mkdir(parents=True)
    with (
        tempfile.TemporaryDirectory(dir=a.result) as tmp,
        (a.result / "summary.csv").open("x", newline="") as s,
        (a.result / "samples.csv").open("x", newline="") as r,
    ):
        summary = csv.writer(s, lineterminator="\n")
        samples = csv.writer(r, lineterminator="\n")
        summary.writerow(
            [
                "image",
                "reader",
                "validation",
                "n",
                "p50_ms",
                "p95_ms",
                "peak_mib",
                "load_min",
                "load_max",
                "reason",
            ]
        )
        samples.writerow(["image", "reader", "block", "rep", "wall_ns", "load1"])
        for path in files:
            run_case(a, path, configs, summary, samples, Path(tmp))
            s.flush()
            r.flush()


if __name__ == "__main__":
    main()
