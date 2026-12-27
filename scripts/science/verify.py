"""Verify downloaded inputs and, optionally, reproduce the saved scores."""

import argparse
import csv
import hashlib
import json
import math
from itertools import zip_longest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2] / "docs/science-data"
PERF = {"cpu", "wall_ms", "cpu_ms", "peak_kib", "output_bytes", "load"}


def check(path, sha):
    with path.open("rb") as f:
        actual = hashlib.file_digest(f, "sha256").hexdigest()
    if sha != actual:
        raise ValueError(f"{path.name} differs from the frozen sample")


def verify_inputs(work):
    for stage in ("pilot", "test"):
        for survey in ("wise", "ztf", "sdss"):
            desc = json.loads((ROOT / stage / f"{survey}.json").read_text())
            check(work / stage / f"{survey}.fits", desc["fits_sha256"])
    for name, row in json.loads((ROOT / "test/files.json").read_text()).items():
        check(work / "hosts" / name, row["sha256"])


def equivalent(x, y):
    if x == y:
        return True
    if not x or not y or len(x) > 32 or len(y) > 32 or not any(c in x for c in ".eE"):
        return False
    try:
        return math.isclose(float(x), float(y), rel_tol=1e-7, abs_tol=1e-7)
    except ValueError:
        return False


def verify_csv(path, actual):
    with path.open(newline="") as f, actual.open(newline="") as g:
        ref = csv.DictReader(f)
        got = csv.DictReader(g)
        if ref.fieldnames != got.fieldnames:
            raise ValueError(f"columns differ in {path.name}")
        count = 0
        timing = path.name.startswith("time-")
        for a, b in zip_longest(ref, got):
            count += 1
            if a is None or b is None or None in b:
                raise ValueError(f"row count or width differs in {path.name}")
            for k, x in a.items():
                y = b[k]
                if timing and k in PERF:
                    if not math.isfinite(float(y)) or float(y) < 0:
                        raise ValueError(f"invalid {k} in {path.name}")
                elif not equivalent(x, y):
                    raise ValueError(f"{path.name}:{count + 1} {k} expected {x!r}, found {y!r}")
    return count


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("work", type=Path)
    p.add_argument("--scores", type=Path)
    args = p.parse_args()
    verify_inputs(args.work)
    print("All 6 images and 3 catalogue files match.")
    if args.scores:
        n = sum(
            verify_csv(path, args.scores / path.relative_to(ROOT)) for path in sorted(ROOT.glob("*/*.csv"))
        )
        print(f"Checked {n} score rows. Timing and resource measurements vary.")


if __name__ == "__main__":
    main()
