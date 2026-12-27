"""Whole CLI to a FITS mask and sky grid. One pinned Linux CPU."""

import hashlib
import os
import re
import statistics
import subprocess
import time
from pathlib import Path
from tempfile import TemporaryDirectory

import numpy as np
from astropy.io import fits
from diffuse import DEFAULT, ac_command, nc_command, options, store
from fields import SCALE, SIZE, checksum, field, header


def run(args, survey, tmp):
    image = tmp / "sky.fits"
    pixels, _, _ = field(args.root, args.dataset, survey, "timing")
    fits.writeto(image, pixels, header(SIZE, SCALE[survey], name=survey))
    original = checksum(image)
    mask, report = tmp / "mask.fits", tmp / "regions.json"
    commands = {
        "astrocrab": ac_command(args, image, mask, args.ac_cut) + ["--report", str(report)],
        "noisechisel": nc_command(args, image, mask, args.nc_cut) + ["--oneelempertile"],
    }
    raw = []
    hashes = {}
    # Verify that the compact sky grid output used for timing keeps exactly
    # the detection map from the full-size sky output used for photometry.
    subprocess.run(commands["noisechisel"][:-1], check=True)
    ref = fits.getdata(mask, "DETECTIONS")
    mask.unlink()
    for block in range(-2, args.blocks):
        order = list(commands)
        if block % 2:
            order.reverse()
        for i, method in enumerate(order + order[::-1]):
            start = time.perf_counter_ns()
            p = subprocess.run([str(args.wrapper), *commands[method]], capture_output=True, check=True)
            wall = (time.perf_counter_ns() - start) / 1e6
            peak, user, system = re.search(rb"@@RSS (\d+) (\S+) (\S+)", p.stderr).groups()
            det = fits.getdata(mask, "DETECTIONS")
            if method == "noisechisel":
                assert np.array_equal(det, ref, equal_nan=True)
            sha = hashlib.sha256(det.tobytes()).hexdigest()
            assert hashes.setdefault(method, sha) == sha
            size = mask.stat().st_size
            mask.unlink()
            if report.exists():
                size += report.stat().st_size
                report.unlink()
            if block >= 0:
                raw.append(
                    {
                        "survey": survey,
                        "method": method,
                        "cut": args.ac_cut if method == "astrocrab" else args.nc_cut,
                        "cpu": args.cpu,
                        "block": block,
                        "order": i,
                        "wall_ms": wall,
                        "cpu_ms": 1000 * (float(user) + float(system)),
                        "peak_kib": int(peak),
                        "output_bytes": size,
                        "load": os.getloadavg()[0],
                        "detection_sha256": sha,
                    }
                )
    assert checksum(image) == original
    store(args.out / f"time-{survey}.csv", raw)
    for method in commands:
        r = [v for v in raw if v["method"] == method]
        print(
            survey,
            method,
            [
                (k, round(statistics.median(d[k] for d in r), 3))
                for k in ("wall_ms", "cpu_ms", "peak_kib", "output_bytes", "load")
            ],
            flush=True,
        )


if __name__ == "__main__":
    p = options()
    p.add_argument("--wrapper", type=Path, required=True, help="compiled scripts/readers/c/rsswrap.c")
    p.add_argument("--blocks", type=int, default=16)
    p.add_argument("--ac-cut", type=float, default=DEFAULT["astrocrab"])
    p.add_argument("--nc-cut", type=float, default=DEFAULT["noisechisel"])
    args = p.parse_args()
    args.binary = args.binary.resolve(strict=True)
    args.out.mkdir(exist_ok=True, parents=True)
    if args.cpu is None:
        p.error("--cpu is required")
    os.sched_setaffinity(0, {args.cpu})
    for survey in args.survey:
        with TemporaryDirectory(dir=args.root) as d:
            run(args, survey, Path(d))
