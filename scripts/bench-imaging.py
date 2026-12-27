#!/usr/bin/env python3
"""Compare equivalent image operations, including reading and writing.

Requires Linux CPU affinity, NumPy, Astropy, astarithmetic and astconvolve.
Use three finite images in HDU 0 of the same shape, unit, filter and exposure.
No star matching, PSF estimation, or Richardson-Lucy step is timed here.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time

for variable in ("OMP_NUM_THREADS", "OPENBLAS_NUM_THREADS", "MKL_NUM_THREADS", "RAYON_NUM_THREADS"):
    os.environ[variable] = "1"

import numpy as np
from astropy.io import fits


def check_stack(a, b):
    with fits.open(a) as ref, fits.open(b) as other:
        if not np.array_equal(ref[1].data, other[1].data):
            raise ValueError("coverage maps differ")
        x, y = ref[0].data, other[2].data
        if not np.all(np.isfinite(x)):
            raise ValueError("use finite inputs for this timing control")
        np.testing.assert_allclose(x, y, rtol=2e-6, atol=1e-6)
        return dict(shape=list(x.shape), max_error=float(abs(x-y).max()), same_counts=True)


def check_filter(a, b):
    x, y = fits.getdata(a, 0), fits.getdata(b, 1)
    peak = float(abs(x).max())
    delta = float(abs(x-y).max())
    if not (x.shape == y.shape and 0 < peak and delta < peak * 2e-5):
        raise ValueError("unsharp masks differ, or the input is not finite")
    return dict(shape=list(x.shape), peak=peak, max_error=delta, fraction_of_peak=delta/peak)


def compare(title, pairs, products, verify, rounds):
    """Alternate AB and BA, unlinking outputs outside the timers."""
    times = {key: [] for key in pairs}
    load = os.getloadavg()[0]
    for i in range(-1, rounds):
        for key in list(pairs)[::(-1 if i % 2 else 1)]:
            start = time.monotonic_ns()
            for cmd in pairs[key]:
                subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
            if i >= 0:
                times[key].append((time.monotonic_ns()-start)/1e6)
        # Compare actual output HDUs before accepting any timing results.
        if i in (-1, rounds-1):
            values = verify(products[0], products[1])
        for filename in products:
            filename.unlink()
    rows = {k: dict(median_ms=statistics.median(t),
                    p95_ms=float(np.percentile(t, 95, method="higher")),
                    samples_ms=t) for k, t in times.items()}
    print(json.dumps(dict(test=title, check=values, cpu=sorted(os.sched_getaffinity(0)),
                          load_1min=[load, os.getloadavg()[0]], results=rows)), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--astrocrab", default="astrocrab")
    parser.add_argument("--cpu", type=int, required=True)
    parser.add_argument("--scratch", type=Path, required=True)
    parser.add_argument("--rounds", type=int, default=20)
    parser.add_argument("--frames", type=Path, nargs=3)
    parser.add_argument("--detail", type=Path)
    opt = parser.parse_args()
    if not (opt.frames or opt.detail) or opt.rounds < 2:
        parser.error("supply --frames or --detail, and at least two rounds")
    if opt.cpu not in os.sched_getaffinity(0):
        parser.error("choose a CPU in the current process affinity")
    os.sched_setaffinity(0, {opt.cpu})
    tool = shutil.which(opt.astrocrab)
    if not tool:
        parser.error("could not find astrocrab")
    for exe in (tool, "astarithmetic", "astconvolve"):
        print(subprocess.check_output([exe, "--version"], text=True).splitlines()[0], flush=True)

    with tempfile.TemporaryDirectory(dir=opt.scratch.resolve()) as tmp:
        root = Path(tmp)
        astro, gnu = root / "astro.fits", root / "gnu.fits"
        if opt.frames:
            a, b, c = [f.resolve() for f in opt.frames]
            compare("mean and number of samples on an assumed grid", {
                "astrocrab": [[tool, "stack", a, b, c, "--align", "none", "--threads", "1",
                               "--json", "-o", astro]],
                "gnuastro": [["astarithmetic", "-q", "-g0", "-N1", "--writeall",
                              a, "set-a", b, "set-b", c, "set-c", "a", "b", "c", "3", "mean",
                              "a", "b", "c", "3", "number", "uint8", "-o", gnu]]
            }, [astro, gnu], check_stack, opt.rounds)
        if opt.detail:
            # Matching separable 41 x 41 Gaussian. Generate numerical weights
            # once outside the timed region. The input field must be finite.
            weights = np.exp(-4*np.log(2)*(np.arange(-20, 21)/10)**2)
            weights = (weights/weights.sum()).astype("float32")
            kernel, blur = root / "weights.fits", root / "blur.fits"
            fits.writeto(kernel, np.outer(weights, weights))
            field = opt.detail.resolve()
            with fits.open(field) as f:
                part = next(str(i) for i, h in enumerate(f) if h.is_image and len(h.shape) == 2)
            compare("unsharp mask, FWHM 10, amount 0.75, damping off", {
                "astrocrab": [[tool, "restore", field, "--method", "unsharp", "--fwhm", "10",
                               "--amount", "0.75", "--damping", "0", "--threads", "1",
                               "--json", "-o", astro]],
                "gnuastro": [["astconvolve", field, "-h", part, "--kernel", kernel, "--khdu=0",
                              "--domain=spatial", "-N1", "-q", "-o", blur],
                             ["astarithmetic", "-q", "-N1", "-h", part, "-h1", field,
                              "set-a", "a", "a", blur, "-", "0.75", "x", "+", "float32", "-o", gnu]]
            }, [astro, gnu, blur], check_filter, opt.rounds)


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as e:
        if e.stderr:
            print(e.stderr.decode(errors="replace").strip())
        raise
