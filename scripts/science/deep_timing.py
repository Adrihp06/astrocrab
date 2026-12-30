"""Synthetic dry run for the one-CPU discovery comparison, no archive data.

The programs use different algorithms. Only the single-image operation of
writing a FITS mask and a compact sky model is timed. The controls compare
detections and empty fields separately. No speed ratio for coaddition,
stream search, halo profiles, depth mapping or injection trials is implied.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess as sp
import time
from tempfile import TemporaryDirectory

from astropy.io import fits
import numpy as np
from scipy import ndimage

from diffuse import ac_command, nc_command
from fields import header


def images(work):
    size = 768
    y, x = np.indices((size, size))
    field = np.random.default_rng(99817).normal(100., 1., size=(size, size))
    field += .12*(x-y)/size
    hdr = header(size, .7, name="Synthetic")
    hdr["OBJECT"] = "Artificial field for throughput tests"
    files = [work / "blank.fits", work / "objects.fits"]
    fits.writeto(files[0], field.astype("f4"), hdr)
    truth = []
    for i in range(6):
        for j in range(6):
            a, b = 63+128*i, 63+128*j
            peak = [.2, .4, .65][j%3]
            sigma = [5., 8., 10.][i%3]
            field += peak*np.exp(-((x-a)**2+(y-b)**2)/(2*sigma**2))
            truth.append((a, b))
    fits.writeto(files[1], field.astype("f4"), hdr)
    return files, truth


def trial(args, work, wrapper):
    (blank, image), truth = images(work)
    mask = work / "mask.fits"
    report = work / "deep.json"
    commands = {
        "deep": ac_command(args, image, mask, 3.875) + ["--report", str(report), "--multiscale-sky"],
        "noisechisel": nc_command(args, image, mask, .99) + ["--oneelempertile"]
    }
    version = {k: sp.check_output([c[0], "--version"], text=True).splitlines()[0] for k, c in commands.items()}
    digests, controls = {}, {}
    samples = {k: [] for k in commands}
    start_load = os.getloadavg()[0]
    for i in range(-3, args.rounds):
        for label, base in list(commands.items())[::1 if i%2 else -1]:
            cmd = base.copy()
            if i == -3:
                cmd[cmd.index(str(image))] = str(blank)
            start = time.monotonic_ns()
            r = sp.run([wrapper, *cmd], capture_output=True)
            wall = (time.monotonic_ns()-start)/1e6
            if r.returncode:
                raise RuntimeError(r.stderr.decode()[:600])
            peak, user, system = map(float, re.search(rb"@@RSS (\d+) (\S+) (\S+)", r.stderr).groups())
            det = fits.getdata(mask, "DETECTIONS", memmap=False)
            if i < -1:
                labels, _ = ndimage.label(det == 1, np.ones((3, 3)))
                keep = np.bincount(labels.ravel()) >= 12
                keep[0] = False
                ct = controls.setdefault(label, {})
                if i == -3:
                    ct["blank_regions"] = int(keep.sum())
                else:
                    ct["objects_regions"] = int(keep.sum())
                    ct["centres_inside"] = int(sum(keep[labels[y, x]] for x, y in truth))
            if i != -3:
                digest = hashlib.sha256(det.tobytes()).hexdigest()
                assert digests.setdefault(label, digest) == digest
            if i >= 0:
                samples[label].append([wall, (user+system)*1000, peak/1024])
            mask.unlink()
            report.unlink(missing_ok=True)
    stats = {}
    for label, data in samples.items():
        wall, cpu, rss = np.asarray(data).T
        stats[label] = dict(version=version[label], median_ms=float(np.median(wall)),
                            p95_ms=float(np.percentile(wall, 95, method="higher")),
                            cpu_ms=float(np.median(cpu)), peak_mib=float(np.median(rss)),
                            controls=controls[label], samples=data)
    print(json.dumps(dict(shape=[768, 768], cpu=args.cpu, order="AB/BA", rounds=args.rounds,
                          load=[start_load, os.getloadavg()[0]], results=stats)))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument("--scratch", type=Path, required=True)
    p.add_argument("--cpu", type=int, required=True)
    p.add_argument("--nc-config", type=Path)
    p.add_argument("--rounds", type=int, default=32)
    a = p.parse_args()
    if a.cpu not in os.sched_getaffinity(0) or a.rounds < 2:
        p.error("check CPU affinity or number of samples")
    os.sched_setaffinity(0, {a.cpu})
    a.binary = a.binary.resolve(strict=True)
    a.noisechisel = shutil.which("astnoisechisel")
    with TemporaryDirectory(dir=a.scratch.resolve()) as directory:
        path = Path(directory)
        launcher = path / "run"
        sp.run(["cc", "-O2", Path(__file__).parents[1] / "readers/c/rsswrap.c", "-o", launcher],
               env=dict(os.environ, TMPDIR=str(path)), check=True)
        trial(a, path, launcher)
