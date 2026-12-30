"""One-CPU detector calibration, including the flat median, from FITS to FITS.
Linux, a C compiler, Astropy, NumPy, astrocrab and GNU Astronomy Utilities.
The input distribution and timing order are deterministic. No network.
"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess as sp
import tempfile
import time

import numpy as np
from astropy.io import fits


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--scratch", type=Path, required=True)
    parser.add_argument("--cpu", type=int, required=True)
    parser.add_argument("--side", type=int, default=2048)
    parser.add_argument("--rounds", type=int, default=32)
    a = parser.parse_args()
    if a.cpu not in os.sched_getaffinity(0) or a.side < 16 or a.rounds < 2:
        parser.error("check affinity, size and sample count")
    os.sched_setaffinity(0, {a.cpu})
    tools = [a.binary.resolve(strict=True), Path(shutil.which("astarithmetic")).resolve(strict=True)]
    names = [sp.check_output([exe, "--version"], text=True).splitlines()[0] for exe in tools]
    scratch = a.scratch.resolve()
    with tempfile.TemporaryDirectory(dir=scratch) as root:
        work = Path(root)
        wrap = work / "run"
        sp.run(["cc", "-O2", Path(__file__).parent / "readers/c/rsswrap.c", "-o", wrap], check=True,
               env=dict(os.environ, TMPDIR=str(work)))
        gen = np.random.default_rng(7461)
        shape = (a.side, a.side)
        header = fits.Header({"FILTER": "r", "EXPTIME": 30., "BUNIT": "ADU"})
        truth = {}
        for file, low, high in [("raw", 200, 3000), ("bias", 99, 110), ("dark", 1, 4), ("flat", 900, 1100)]:
            v = gen.uniform(low, high, size=shape).astype("f4")
            header["EXPTIME"] = 15. if file == "dark" else 30.
            fits.writeto(work / f"{file}.fits", v, header)
            truth[file] = v
        true = (truth["raw"].astype("f8") - truth["bias"] - 2*truth["dark"]) * (
            np.median(truth["flat"].astype("f8")) / truth["flat"])
        del truth, v
        commands = [
            [tools[0], "calibrate", "raw.fits", "--bias", "bias.fits", "--dark", "dark.fits",
             "--flat", "flat.fits", "--threads", "1", "--json", "-o", "a.fits"],
            [tools[1], "-q", "-g0", "-N1", "--minmapsize=10000000000", "raw.fits", "bias.fits", "-",
             "dark.fits", "2", "x", "-", "flat.fits", "set-f", "f", "f", "medianvalue", "/", "/", "-o", "g.fits"]
        ]
        data = [[], []]
        errors = [0., 0.]
        load = os.getloadavg()[0]
        for i in range(-2, a.rounds):
            for k in [i % 2, 1-i % 2]:
                cmd = commands[k]
                start = time.monotonic_ns()
                proc = sp.run([wrap, *cmd], cwd=work, capture_output=True)
                elapsed = (time.monotonic_ns()-start)/1e6
                if proc.returncode:
                    raise RuntimeError(proc.stderr.decode())
                kb, user, system = map(float, re.search(rb"@@RSS ([\d]+) ([.\d]+) ([.\d]+)", proc.stderr).groups())
                if i >= 0:
                    data[k].append([elapsed, (user+system)*1000, kb/1024])
                path = work / cmd[-1]
                if i in (-2, a.rounds-1):
                    pixels = fits.getdata(path)
                    np.testing.assert_allclose(pixels, true, rtol=5e-7, atol=1e-4)
                    errors[k] = max(errors[k], float(np.max(np.abs(pixels-true))))
                    del pixels
                path.unlink()
        summary = {}
        for k, cases in enumerate(data):
            wall, cpu, rss = np.asarray(cases).T
            summary[names[k]] = dict(median_ms=float(np.median(wall)), p95_ms=float(np.percentile(wall, 95, method="higher")),
                cpu_ms=float(np.median(cpu)), peak_mib=float(np.median(rss)), max_abs_error=errors[k], samples=cases)
        print(json.dumps(dict(shape=shape, cpu=a.cpu, order="AB/BA", load=[load, os.getloadavg()[0]], results=summary)))


if __name__ == "__main__":
    main()
