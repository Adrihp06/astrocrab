"""Verify every physical float32 value separately from time and memory measurements.

python -I pixels.py INPUT_DIR REF CAND CPU[,CPU...]
Needs numpy and fitsio. Writes a CSV to stdout. Only one temporary dump is live.
"""

import csv
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import fitsio
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "readers"))
import fitsref

root = Path(sys.argv[1]).resolve()
binaries = [Path(p).resolve() for p in sys.argv[2:4]]
cpus = {int(cpu) for cpu in sys.argv[4].split(",")}
os.sched_setaffinity(0, cpus)
if os.sched_getaffinity(0) != cpus:
    sys.exit("requested CPUs are not all available")
log = csv.writer(sys.stdout, lineterminator="\n")
log.writerow(
    (
        "image",
        "operation",
        "pixels",
        "nulls",
        "ref_errors",
        "cand_errors",
        "ref_vs_cand_bits",
        "sha256_f32_le",
    )
)
failed = False


def readback(binary, path, mode, part, expected, scratch):
    dump = scratch / "pixels.bin"
    subprocess.run([binary, path, "1", mode, str(part), dump], check=True, stdout=subprocess.DEVNULL)
    got = np.fromfile(dump, dtype="<f4")
    dump.unlink()
    if got.size != expected.size:
        raise ValueError(f"{path}: wrong shape ({got.size}, expected {expected.size})")
    errors = 0
    for start in range(0, expected.size, 1 << 18):
        block = slice(start, start + (1 << 18))
        a, b = expected[block], got[block]
        # Null payloads may differ across readers. Signed zeros count.
        errors += np.count_nonzero((a.view("<u4") != b.view("<u4")) & ~(np.isnan(a) & np.isnan(b)))
    return got, errors


def check(path, scratch):
    part = 1 if path.suffix == ".fz" else 0
    if part:
        # Stored tiles and quantisation, including subtractive dithering.
        truth = fitsio.read(str(path), ext=part).astype("<f4")
    else:
        truth = fitsref.truth(path).astype("<f4")
    if truth.ndim != 2:
        raise ValueError(f"{path} is not a two-dimensional image")
    failed = False
    for mode in ("full", "center256"):
        if mode == "center256" and min(truth.shape) < 256:
            continue
        y, x = (n // 2 for n in truth.shape)
        wanted = (truth if mode == "full" else truth[y - 128 : y + 128, x - 128 : x + 128]).ravel()
        (a, ae), (b, be) = [readback(binary, path, mode, part, wanted, scratch) for binary in binaries]
        changed = np.count_nonzero(a.view("<u4") != b.view("<u4"))
        log.writerow(
            (
                path.name,
                mode,
                wanted.size,
                np.count_nonzero(np.isnan(wanted)),
                ae,
                be,
                changed,
                hashlib.sha256(b).hexdigest(),
            )
        )
        sys.stdout.flush()
        failed |= bool(ae or be or changed)
        del a, b
    return failed


paths = sorted(root.glob("*.fits*"))
if not paths:
    sys.exit("no FITS inputs")
with tempfile.TemporaryDirectory(dir=root.parent) as tmp:
    for path in paths:
        failed |= check(path, Path(tmp))
if failed:
    sys.exit("pixel mismatch")
