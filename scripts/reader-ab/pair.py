"""Two visible frames, one CPU. Usage: python3 -I pair.py BIN OUTPUT CPU FITS [FITS ...].

Requires fitsio (CFITSIO) and NumPy for a full independent pixel check.
The two initial reads in each process are recorded separately. Later reads
include retiring the older reference in the new-allocation control.
"""
import csv
import math
import os
from pathlib import Path
import statistics
import subprocess
import sys

import fitsio
import numpy as np


def probe(path, mode, n, dump=None):
    cmd = [binary, str(path), str(n), mode, "0"]
    if dump is not None:
        cmd.append(str(dump))
    lines = subprocess.check_output(cmd, text=True).splitlines()
    peak = int(lines.pop().split()[1]) / 1024
    rows = [r.split(",") for r in lines]
    assert len(rows) == n
    return rows, peak


def check(path):
    ref = np.asarray(fitsio.read(str(path)), dtype=np.float32)
    for mode in ("pair", "pair-new"):
        f = out / (mode + ".float32")
        probe(path, mode, 3, f)
        try:
            actual = np.fromfile(f, dtype="<f4").reshape(ref.shape)
            assert np.array_equal(ref, actual, equal_nan=True)
            assert np.array_equal(np.signbit(ref[ref == 0]), np.signbit(actual[actual == 0]))
        finally:
            f.unlink()
    return ref.size


def p95(xs):
    return sorted(xs)[math.ceil(.95 * len(xs)) - 1]


def measure(path):
    pixels = check(path)
    stats = {}
    sums = set()
    for block in range(8):
        for mode in (("pair", "pair-new") if block % 2 else ("pair-new", "pair")):
            load = os.getloadavg()[0]
            rows, peak = probe(path, mode, 32)
            wall, cpu, faults, ram, first = stats.setdefault(mode, ([], [], [], [], []))
            ram.append(peak)
            for i, dt, ns, minor, vol, invol, signature in rows:
                sums.add(signature)
                raw.writerow([path.name, block, mode, i, dt, ns, minor, vol, invol, signature, peak, load])
                if int(i) < 2:
                    first.append(int(dt) / 1e6)
                else:
                    wall.append(int(dt) / 1e6)
                    cpu.append(int(ns) / 1e6)
                    faults.append(int(minor))
    assert len(sums) == 1
    med = statistics.median
    for mode, (wall, cpu, faults, ram, first) in stats.items():
        row = [path.name, pixels, mode, len(wall), *[round(t, 3) for t in
               (med(first), med(wall), p95(wall), med(cpu), med(faults), med(ram))]]
        print(*row, flush=True)
        summary.writerow(row)


if __name__ == "__main__":
    binary, folder, core, *files = sys.argv[1:]
    os.sched_setaffinity(0, {int(core)})
    out = Path(folder)
    out.mkdir(exist_ok=False)
    with (out / "samples.csv").open("x", newline="") as a, (out / "pair.csv").open("x", newline="") as b:
        raw = csv.writer(a, lineterminator="\n")
        raw.writerow("file block mode read ns cpu_ns minor voluntary involuntary signature rss_mib load".split())
        summary = csv.writer(b, lineterminator="\n")
        summary.writerow("file pixels mode reads first_two_ms median_ms p95_ms cpu_ms minor rss_mib".split())
        for file in files:
            measure(Path(file))
