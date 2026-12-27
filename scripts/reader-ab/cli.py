#!/usr/bin/env python3
"""Compare the CLI from two builds with the same gzipped FITS on one Linux CPU.

Usage: python3 -I cli.py BASE TEST RSSWRAP REAL.fits.gz OUT.csv [blocks] [cpu] [--wise]
Use a field with WCS larger than 512 by 512. The measurements include startup and
the HTML write. The JSON/HTML equality checks and the digest run after the timer.
Compile rsswrap.c in scripts/readers/c with cc -O2 to measure one child without
inheriting the peak of Python. Results stay local. Commands make no requests.
With --wise, expect the v0.6.3 date failure and the new archive warning on
IRSA 02659r140-w2-int-1b. Verify those separately and compare all other checks.
"""

import csv
import hashlib
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import sys
import tempfile
import time

wise = sys.argv[-1] == "--wise"
if wise:
    sys.argv.pop()
base, test, wrapper, image, dest = map(lambda x: Path(x).resolve(), sys.argv[1:6])
blocks = int(sys.argv[6]) if len(sys.argv) > 6 else 12
cpu = int(sys.argv[7]) if len(sys.argv) > 7 else 8
os.sched_setaffinity(0, {cpu})
env = dict(os.environ, CI="1", RAYON_NUM_THREADS="1", OMP_NUM_THREADS="1")
digest = hashlib.sha256(image.read_bytes()).hexdigest()


def check_wise(doc, variant, code):
    (date,) = (c for c in doc["checks"] if c["id"] == "date")
    readings = date["measurements"]
    expected = (
        {
            "counts": {"fail": 1, "not_evaluable": 2, "ok": 3, "warning": 2},
            "exit_code": 4,
            "verdict": "failures",
        }
        if variant == "A"
        else {
            "counts": {"fail": 0, "not_evaluable": 2, "ok": 3, "warning": 3},
            "exit_code": 2,
            "verdict": "warnings",
        }
    )
    if doc.pop("overall") != expected or code != expected["exit_code"]:
        raise ValueError(f"unexpected WISE verdict for {variant}")
    if variant == "A":
        if date["status"] != "fail" or readings != {"keywords": []}:
            raise ValueError("unexpected baseline date")
    elif (
        date["status"] != "warning"
        or readings["used_utc"] is not None
        or readings["sequence_utc"] != "2019-02-02T16:24:21.521+00:00"
        or readings["sequence_keyword"] != "MJD_OBS"
    ):
        raise ValueError("unexpected candidate date")
    doc["checks"].remove(date)


def once(binary, command, folder):
    name = folder / "output.html"
    args = {
        "identify": ["--pixel", "512", "512", "--origin", "1", "--offline", "--json"],
        "doctor": ["--json"],
        "view": ["--no-open", "-o", str(name)],
        "annotate": ["--offline", "--format", "json"],
    }[command]
    if name.exists():
        name.unlink()
    start = time.perf_counter_ns()
    run = subprocess.run([wrapper, binary, command, image, *args], env=env, cwd=folder, capture_output=True)
    wall_ms = (time.perf_counter_ns() - start) / 1e6
    if run.returncode not in ((0, 2, 3, 4) if command == "doctor" else (0,)):
        raise RuntimeError(run.stderr.decode())
    rss, user, system = re.search(rb"@@RSS (\d+) (\S+) (\S+)", run.stderr).groups()
    if command == "view":
        data = name.read_bytes()
    else:
        doc = json.loads(run.stdout)
        doc.pop("generated_utc", None)
        if wise and command == "doctor":
            check_wise(doc, "A" if binary == base else "B", run.returncode)
        data = json.dumps(doc, sort_keys=True).encode()
    return (
        run.returncode,
        round(wall_ms, 4),
        int(rss),
        float(user),
        float(system),
        hashlib.sha256(data).hexdigest(),
    )


with tempfile.TemporaryDirectory(dir=dest.parent) as tmp, dest.open("x") as f:
    env["ASTROCRAB_DATA"] = tmp
    w = csv.writer(f)
    w.writerow(["command", "block", "variant", "exit", "ms", "peak_kib", "user_s", "sys_s", "sha256"])
    for cmd in ("identify", "doctor", "annotate", "view"):
        samples = {"A": [], "B": []}
        expected = None
        for b in range(blocks):
            for v in "ABBA" if b % 2 == 0 else "BAAB":
                result = once(base if v == "A" else test, cmd, Path(tmp))
                signature = (None if wise and cmd == "doctor" else result[0], result[-1])
                if expected is None:
                    expected = signature
                if signature != expected:
                    raise RuntimeError(f"Different output or exit in {cmd}, block {b}, variant {v}")
                samples[v].append(result)
                w.writerow([cmd, b, v, *result])
                f.flush()
        for v, rows in samples.items():
            ms = [r[1] for r in rows]
            print(
                cmd,
                v,
                len(rows),
                "median/p95 ms, peak MiB",
                *[
                    round(x, 2)
                    for x in (
                        statistics.median(ms),
                        statistics.quantiles(ms, n=100, method="inclusive")[94],
                        statistics.median(r[2] for r in rows) / 1024,
                    )
                ],
                flush=True,
            )
if hashlib.sha256(image.read_bytes()).hexdigest() != digest:
    raise RuntimeError("Input file changed")
