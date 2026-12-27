#!/usr/bin/env python3
"""Measure a sampled first image and the complete window under Xvfb on Linux.

python3 -I scripts/reader-ab/paint.py RELEASE DEVELOPMENT NEW_DIR FITS [FITS ...]
Use a fresh 1600x1000 Xvfb and no window manager. Each child has one reader
thread and inherits taskset for the GUI and graphics driver. Polls use xwd.
These are upper bounds for visible paint, including process startup and capture.
Use fields containing a range of grey levels in the centre of the frame.
"""

import argparse
import csv
import importlib.util
import os
from pathlib import Path
import re
import statistics
import struct
import subprocess
import time

spec = importlib.util.spec_from_file_location("window", Path(__file__).with_name("window.py"))
window = importlib.util.module_from_spec(spec)
spec.loader.exec_module(window)


def inspect(pixels):
    h = struct.unpack_from(">25I", pixels)
    start, w, height, size = h[0] + h[19] * 12, h[4], h[5], h[12]
    if h[11] != 32 or h[7] != 0 or w != 1280 or height != 800:
        raise ValueError(f"expected a 1280x800 window at 1x, 32 bpp little-endian, got {h!r}")
    # The pending and complete layouts share this part of the field. Ignore
    # status text, the background, the logo and uniformly cleared surfaces.
    centre = set()
    for y in range(250, 570, 11):
        row = start + y * size
        centre.update(pixels[row + 350 * 4 : row + 730 * 4 : 4 * 13])
    # The measured state has the light inspector on the right. Neither a
    # dark empty canvas nor a preview has that inspector.
    side = [pixels[start + y * size + 1190 * 4] for y in range(180, 720, 19)]
    return len(centre) >= 12, sum(c > 210 for c in side) > len(side) * 0.7


def trial(root, binary, image, variant, seq, keep):
    logname = f"{image.name}-{seq}-{variant}"
    start = time.perf_counter_ns()
    first = ready = preview = None
    samples = 0
    with window.viewer(root, binary, image, logname, "--offline") as (proc, log):
        wid = window.wait_for(lambda: window.window_of(proc), "no mapped window", 30)
        while time.perf_counter_ns() - start < 45_000_000_000:
            pixels = subprocess.check_output(["xwd", "-silent", "-screen", "-id", str(wid)], timeout=4)
            end = time.perf_counter_ns()
            samples += 1
            shown, controls = inspect(pixels)
            elapsed = (end - start) / 1e6
            if shown and first is None:
                first = elapsed
                preview = not controls
                if keep and preview:
                    (root / f"{image.name}-{variant}-preview.xwd").write_bytes(pixels)
            if shown and controls and "the window is ready" in log.read_text():
                ready = elapsed
                if keep:
                    (root / f"{image.name}-{variant}-ready.xwd").write_bytes(pixels)
                break
            time.sleep(0.005)
        window.check(ready is not None, f"no rendered field and inspector in {logname}")
        del pixels
        time.sleep(0.08)
        status = Path(f"/proc/{proc.pid}/status").read_text()
        peak = int(re.search(r"VmHWM:\s+([0-9]+)", status)[1]) / 1024
        det = int(re.search(r"(\d+) detections; the window is ready", log.read_text())[1])
        window.close_window(wid)
        window.check(proc.wait(8) == 0, "could not close the window")
    return [
        image.name,
        variant,
        seq,
        first,
        ready,
        int(preview),
        peak,
        samples,
        det,
        round(os.getloadavg()[0], 2),
    ]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("release", "development", "out"):
        parser.add_argument(name, type=Path)
    parser.add_argument("images", type=Path, nargs="+")
    parser.add_argument("--blocks", type=int, default=5)
    parser.add_argument("--keep", action="store_true", help="save display dumps for the first pair")
    a = parser.parse_args()
    root = a.out.resolve()
    root.mkdir(parents=True)
    (root / "query.py").write_text("#!/bin/sh\ntouch should-not-run\n")
    (root / "query.py").chmod(0o700)
    bins = {"A": a.release.resolve(strict=True), "B": a.development.resolve(strict=True)}
    with (root / "paint.csv").open("x", newline="") as out:
        w = csv.writer(out, lineterminator="\n")
        w.writerow(
            [
                "file",
                "variant",
                "sequence",
                "first_ms",
                "ready_ms",
                "preview",
                "peak_mib",
                "samples",
                "detections",
                "load1",
            ]
        )
        for path in a.images:
            image = path.resolve(strict=True)
            before = window.digest(image)
            records = []
            for block in range(-1, a.blocks):
                order = "AB" if block == -1 else ("ABBA" if block % 2 == 0 else "BAAB")
                for i, variant in enumerate(order):
                    seq = block * 4 + i
                    row = trial(root, bins[variant], image, variant, seq, a.keep and seq < 0)
                    if block >= 0:
                        records.append(row)
                        w.writerow(row)
                        out.flush()
            window.check(before == window.digest(image), "FITS changed")
            window.check(len({row[8] for row in records}) == 1, "detection counts differ")
            window.check(not (root / "should-not-run").exists(), "offline query attempted")
            for variant in "AB":
                rows = [r for r in records if r[1] == variant]
                m = [round(statistics.median(r[i] for r in rows), 2) for i in [3, 4, 6]]
                print(
                    path.name,
                    variant,
                    len(rows),
                    "medians (first ms, ready ms, peak MiB)",
                    m,
                    "with preview",
                    sum(r[5] for r in rows),
                    flush=True,
                )


if __name__ == "__main__":
    main()
