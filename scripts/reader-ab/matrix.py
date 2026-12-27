"""Reproduce the paired Linux FITS reader measurements from a fixture directory.

Usage: python3 -I matrix.py INPUT_DIR NEW_DIR REF CAND --cpu 8 --blocks 12 --reps 11
The first read of each process is kept separately. Warm the page cache by reading
the file once. Do not clear other jobs' caches or change system memory settings.
"""

import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import statistics
import subprocess
import sys


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def summary(rows, cpus):
    """Report each epoch separately. VmHWM describes the process, not an individual read."""
    if len({r["sumbits"] for r in rows}) != 1:
        raise ValueError("sampled results differ")
    for first in (False, True):
        group = [r for r in rows if (int(r["rep"]) == 0) == first]
        if not group:
            continue
        result = {"epoch": "first" if first else "subsequent"}
        blocks = sorted({int(r["block"]) for r in group})
        pairs = {}
        for tag, letter in (("ref", "A"), ("cand", "B")):
            sample = [r for r in group if r["variant"] == letter]
            if not sample or len(sample) * 2 != len(group):
                raise ValueError("unbalanced measurements")
            pairs[tag] = {}
            for block in blocks:
                part = [r for r in sample if int(r["block"]) == block]
                pairs[tag][block] = statistics.median(int(r["wall_ns"]) for r in part)
            wall = [int(r["wall_ns"]) / 1e6 for r in sample]
            result["n_each"] = len(wall)
            result[f"{tag}_p50_ms"] = round(statistics.median(wall), 6)
            result[f"{tag}_p95_ms"] = round(statistics.quantiles(wall, n=100, method="inclusive")[94], 6)
            # Every process contributes one peak, including its initial read.
            peaks = {(r["block"], r["proc"]): int(r["vmhwm_kib"]) for r in sample}
            result[f"{tag}_peak_mib"] = round(statistics.median(peaks.values()) / 1024, 3)
            result[f"{tag}_minflt"] = statistics.median(int(r["minflt"]) for r in sample)
            # schedstat measures the main thread alone.
            result[f"{tag}_cpu_ms"] = (
                round(statistics.median(int(r["cpu_ns"]) for r in sample) / 1e6, 6) if len(cpus) == 1 else ""
            )
        result["delta_pct"] = round(100 * (result["cand_p50_ms"] / result["ref_p50_ms"] - 1), 2)
        result["p95_delta_pct"] = round(100 * (result["cand_p95_ms"] / result["ref_p95_ms"] - 1), 2)
        result["faster_blocks"] = sum(pairs["cand"][b] < pairs["ref"][b] for b in blocks)
        result["blocks"] = len(blocks)
        result["load_min"] = min(float(r["load1"]) for r in group)
        result["load_max"] = max(float(r["load1"]) for r in group)
        yield result


def read_one(path, mode, args, cpus):
    raw = args.output / f"{mode}-{path.name}.csv"
    hdu = 1 if path.suffix == ".fz" else 0
    runner = Path(__file__).with_name("run_ab.py")
    env = os.environ.copy()
    env.pop("MODE_B", None)
    cmd = [
        sys.executable,
        "-I",
        runner,
        raw,
        path,
        str(args.blocks),
        "2",
        str(args.reps),
        mode,
        args.cpu,
        args.ref,
        args.cand,
        str(hdu),
    ]
    reference = digest(path)
    subprocess.run(cmd, check=True, env=env)
    with raw.open() as f:
        rows = list(csv.DictReader(f))
    if len(rows) != 4 * args.blocks * args.reps or digest(path) != reference:
        raise ValueError(f"{path.name}: incomplete run or changed input")
    yield from summary(rows, cpus)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("input", "output", "ref", "cand"):
        parser.add_argument(name, type=lambda s: Path(s).resolve())
    parser.add_argument("--cpu", required=True, help="comma-separated logical CPUs")
    parser.add_argument("--blocks", type=int, default=12)
    parser.add_argument("--reps", type=int, default=11, help="reads per process, including its first")
    parser.add_argument("--mode", nargs="+", choices=("full", "center256", "into"), default=["full"])
    parser.add_argument("--match", type=re.compile, default=".", help="regular expression on input names")
    args = parser.parse_args()
    if args.blocks < 1 or args.reps < 1:
        parser.error("positive block and repetition counts are required")
    if len(set(args.mode)) != len(args.mode):
        parser.error("specify each mode once")
    cpus = {int(c) for c in args.cpu.split(",")}
    if not cpus <= os.sched_getaffinity(0):
        parser.error("requested CPUs are not all available")
    paths = sorted(p for p in args.input.glob("*.fits*") if p.is_file() and args.match.search(p.name))
    if not paths:
        parser.error("no matching files")
    args.output.mkdir(parents=True)
    metadata = dict(
        ref_sha256=digest(args.ref),
        cand_sha256=digest(args.cand),
        cpu=sorted(cpus),
        blocks=args.blocks,
        reps=args.reps,
        modes=args.mode,
        inputs={p.name: digest(p) for p in paths},
        kernel=platform.release(),
        machine=platform.machine(),
    )
    (args.output / "run.json").write_text(json.dumps(metadata, indent=2) + "\n")
    with (args.output / "summary.csv").open("x", newline="") as out:
        writer = None
        for mode in args.mode:
            for path in paths:
                for stats in read_one(path, mode, args, cpus):
                    record = dict(image=path.name, mode=mode, **stats)
                    if writer is None:
                        writer = csv.DictWriter(out, fieldnames=record, lineterminator="\n")
                        writer.writeheader()
                    writer.writerow(record)
                    out.flush()
                    if stats["epoch"] == "subsequent" or args.reps == 1:
                        print(
                            path.name,
                            mode,
                            stats["ref_p50_ms"],
                            stats["cand_p50_ms"],
                            stats["delta_pct"],
                            stats["p95_delta_pct"],
                            stats["faster_blocks"],
                            flush=True,
                        )


if __name__ == "__main__":
    main()
