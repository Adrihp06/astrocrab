#!/usr/bin/env python3
"""Measure X11 pointer motion to the correct coordinate strip, including X transport.

Pass two desktop executables, a new output directory and FITS paths under the
same fresh Xvfb as paint.py. No pointer movements outside that isolated display.
"""

import argparse
import csv
import ctypes as C
import ctypes.util
import importlib.util
import os
from pathlib import Path
import statistics
import time

spec = importlib.util.spec_from_file_location("window", Path(__file__).with_name("window.py"))
window = importlib.util.module_from_spec(spec)
spec.loader.exec_module(window)


class XImage(C.Structure):
    _fields_ = [
        ("width", C.c_int), ("height", C.c_int), ("offset", C.c_int),
        ("format", C.c_int), ("data", C.c_void_p)
    ] + [(k, C.c_int) for k in ("order", "unit", "bit_order", "pad", "depth", "stride", "bpp")]


def measure(x, display, wid):
    def warp(i):
        x.XWarpPointer(display, 0, C.c_ulong(wid), 0, 0, 0, 0, *[(267, 301), (642, 519)][i])
        x.XFlush(display)

    def capture():
        img = x.XGetImage(display, C.c_ulong(wid), 150, 775, 225, 22, C.c_ulong(0xFFFFFFFF), 2)
        window.check(img, "no XImage")
        try:
            v = img.contents
            window.check(v.bpp == 32, "use a 24-bit Xvfb")
            return C.string_at(v.data, v.height * v.stride)
        finally:
            x.XDestroyImage(img)

    # Train the two exact pixel signatures after the image has settled.
    targets = []
    for i in [0, 1]:
        warp(i)
        time.sleep(0.25)
        targets.append(capture())
    window.check(targets[0] != targets[1], "the pointer did not move the coordinate readout")
    for n in range(40):
        target = targets[n % 2]
        window.check(capture() != target, "the current position already matched the requested position")
        t0 = time.perf_counter_ns()
        warp(n % 2)
        while capture() != target:
            window.check(time.perf_counter_ns() - t0 < 2e9, f"stale readout on motion {n}")
            time.sleep(0.0007)
        yield (time.perf_counter_ns() - t0) / 1e6
        time.sleep(0.02 + 0.003 * (n % 7))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("before", "after", "out"):
        parser.add_argument(name, type=Path)
    parser.add_argument("images", type=Path, nargs="+")
    a = parser.parse_args()
    root = a.out.resolve()
    root.mkdir(parents=True)
    x = C.CDLL(ctypes.util.find_library("X11") or "libX11.so.6")
    x.XOpenDisplay.restype = C.c_void_p
    x.XGetImage.restype = C.POINTER(XImage)
    d = C.c_void_p(x.XOpenDisplay(None))
    window.check(d.value, "could not open display")
    bins = {"A": a.before.resolve(strict=True), "B": a.after.resolve(strict=True)}
    try:
        with (root / "pointer.csv").open("x", newline="") as out:
            w = csv.writer(out, lineterminator="\n")
            w.writerow(["file", "variant", "trial", "motion", "ms", "load1"])
            for p in a.images:
                image = p.resolve(strict=True)
                digest = window.digest(image)
                rows = {"A": [], "B": []}
                for n, k in enumerate("ABBA"):
                    with window.viewer(root, bins[k], image, f"{p.name}-{n}", "--offline") as (proc, log):
                        wid = window.wait_for(lambda: window.window_of(proc), "no window", 30)
                        window.wait_for(lambda: "window is ready" in log.read_text(), "no field", 40)
                        time.sleep(0.25)
                        for i, t in enumerate(measure(x, d, wid)):
                            rows[k].append(t)
                            w.writerow([p.name, k, n, i, round(t, 3), round(os.getloadavg()[0], 2)])
                        window.close_window(wid)
                        window.check(proc.wait(8) == 0, "could not close the window")
                window.check(digest == window.digest(image), "modified input")
                for k, v in rows.items():
                    print(p.name, k, len(v), "median/p95 ms", round(statistics.median(v), 2),
                          round(sorted(v)[int(len(v)*0.95)-1], 2), flush=True)
    finally:
        x.XCloseDisplay(d)


if __name__ == "__main__":
    main()
