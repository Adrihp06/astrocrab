#!/usr/bin/env python3
"""Check the real 1:1 desktop renderer, pointer and exported FITS coordinates.

Use a private X11 screen of at least 2700 by 1700, without a window manager.
The same small integer plane is read both eagerly and by region. Needs
Astropy, NumPy, Pillow with XCB and xdotool. No services are required.
"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import subprocess as sp
import tempfile
import time

from astropy.io import fits
import numpy as np
from PIL import ImageGrab


def xdo(*args):
    return sp.check_output(["xdotool", *map(str, args)], text=True, timeout=10).strip()


def wait(proc, test, log, message):
    until = time.monotonic() + 30
    while time.monotonic() < until and proc.poll() is None:
        if test():
            return
        time.sleep(0.03)
    raise RuntimeError(f"{message}\n{log.read_text()[-500:]}")


def check(binary, path, data, mode, scale):
    work = path.parent / f"{mode}-{scale}"
    work.mkdir()
    log = work / "viewer.log"
    command = [binary, "view", path, "--window", "--offline", "--threads", "1",
               "--" + mode, "--center", "1025,1025", "--limits", "0,255", "--verbose"]
    env = dict(os.environ, LP_NUM_THREADS="1", WINIT_X11_SCALE_FACTOR=str(scale))
    with log.open("wb") as stream:
        viewer = sp.Popen(command, cwd=work, env=env, stderr=stream, stdout=sp.DEVNULL)
    try:
        ready = "region view ready:" if mode == "tiles" else "the window is ready"
        wait(viewer, lambda: ready in log.read_text(), log, "image never ready")
        window = xdo("search", "--sync", "--onlyvisible", "--all", "--pid", viewer.pid,
                     "--name", "Astrocrab View - pick.fits").splitlines()[-1]
        xdo("windowfocus", window)
        geom = dict(line.split("=") for line in xdo("getwindowgeometry", "--shell", window).splitlines())
        left, top, w, h = (int(geom[k]) for k in ("X", "Y", "WIDTH", "HEIGHT"))
        if abs(w - 1280 * scale) > 1 or abs(h - 800 * scale) > 1:
            raise RuntimeError(f"window {w}x{h} at {scale}x")
        # The CLI ready line precedes the swap. Wait for 1:1 detail (a high
        # horizontal gradient in this pattern) so we never test the preview.
        def screenshot():
            shot = ImageGrab.grab(xdisplay=os.environ["DISPLAY"], bbox=(left, top, left+w, top+h))
            return np.array(shot)[:, :, 0]

        def resolved():
            sample = screenshot()[315:540, 334:560].astype(int)
            return np.median(np.abs(np.diff(sample, axis=1))) > 20

        wait(viewer, resolved, log, "still showing a preview at 1:1")
        frame = screenshot()
        # Include the 502 -> 501.99998 round-off case at fractional scale.
        points = [(502, 502), *((round(x*scale), round(y*scale))
                  for x, y in [(232, 280), (430, 426), (431, 427), (654, 325)])]
        worst = 0
        for n, (x, y) in enumerate(points):
            xdo("mousemove", "--window", window, x, y, "click", 1)
            time.sleep(0.15)
            xdo("key", "--clearmodifiers", "ctrl+e")
            suffix = "" if n == 0 else f"-{n}"
            out = work / f"pick.selection{suffix}.json"
            wait(viewer, lambda: out.is_file() and out.stat().st_size, log, "no selection")
            doc = json.loads(out.read_bytes())
            i, j = (math.floor(doc["clicked"][k] + 0.5) - 1 for k in ("x", "y"))
            if mode == "tiles" and doc["pixel"] != {"x": i+1, "y": j+1, "value": data[j, i]}:
                raise ValueError(f"{mode} @{scale} inconsistent pixel for {(x, y)}")
            expected = data[j+125:j-125:-1, i-125:i+125]
            screen = frame[y-125:y+125, x-125:x+125]
            diff = int(np.abs(expected.astype(int) - screen).max())
            if diff:
                raise ValueError(f"{mode} @{scale} screen {(x, y)} is {frame[y, x]}, "
                                 f"FITS {(i+1, j+1)} is {data[j, i]}, maximum error {diff}")
            worst = max(worst, diff)
        print(json.dumps({"mode": mode, "dpi_scale": scale, "clicks": len(points),
                          "samples": len(points) * 250**2, "max_error": worst}), flush=True)
    finally:
        if viewer.poll() is None:
            viewer.terminate()
        viewer.wait(timeout=10)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--scale", nargs="+", type=float, default=[1., 1.25, 1.5, 2.])
    parser.add_argument("--mode", nargs="+", choices=["full", "tiles"], default=["tiles", "full"])
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as work:
        path = Path(work) / "pick.fits"
        y, x = np.ogrid[:2049, :2049]
        data = (21 + (x*43 + y*17 + x*y % 19) % 221).astype(np.int16)
        fits.PrimaryHDU(data).writeto(path)
        before = hashlib.sha256(path.read_bytes()).digest()
        for scale in args.scale:
            for mode in args.mode:
                check(args.binary.resolve(strict=True), path, data, mode, scale)
        if hashlib.sha256(path.read_bytes()).digest() != before:
            raise ValueError("the viewer modified the FITS file")


if __name__ == "__main__":
    main()
