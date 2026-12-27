"""Integration control for a foreground and a negative footprint on an odd grid.
Run with --native on a 1600x1000 Xvfb display before layer.cjs.
"""

import argparse
import importlib.util
import json
import struct
import subprocess as sp
import time
from pathlib import Path

import numpy as np
from astropy.io import fits
from fields import checksum, header
from wcs import check_sky

ap = argparse.ArgumentParser(description=__doc__)
ap.add_argument("binary", type=Path)
ap.add_argument("work", type=Path)
ap.add_argument("--native", action="store_true")
a = ap.parse_args()
binary = a.binary.resolve(strict=True)
work = a.work.resolve()
work.mkdir()
w, h = 281, 239
y, x = np.mgrid[1 : h + 1, 1 : w + 1]
targets = [(78, 66, 1), (190, 173, 2)]
sky = np.random.default_rng(921).normal(100.0, 1.0, (h, w))
for cx, cy, label in targets:
    sky += (1.3 if label == 1 else -1.3) * np.exp(-0.5 * ((x - cx) ** 2 + (y - cy) ** 2) / 9.0**2)
sky[67:73, 84:87] = np.nan
field = work / "diffuse.fits"
fits.writeto(field, sky.astype("f4"), header(h, 0.396))
sha = checksum(field)
sp.run(
    [
        binary,
        "deep",
        field,
        "--sky-level",
        "100",
        "--scales",
        "9,17,33",
        "--zero-point",
        "24.0",
        "--map",
        "mask.fits",
        "--report",
        "layer.json",
        "--ds9",
        "bounds.reg",
    ],
    cwd=work,
    check=True,
)
doc = json.loads((work / "layer.json").read_text())
mask = fits.getdata(work / "mask.fits")
check_sky(field, work / "mask.fits")
archive = Path(__file__).resolve().parents[2] / "site" / "sky.fits"
checklist = [archive]
for j in range(2):
    hdr = fits.getheader(field)
    if j:
        hdr["CROTA2"] = 37.0
    else:
        hdr.update({"PC1_1": 0.8, "PC1_2": -0.6, "PC2_1": 0.6, "PC2_2": 0.8})
    fn = work / f"rotated-{j}.fits"
    fits.writeto(fn, sky.astype("f4"), hdr)
    checklist.append(fn)
for source in checklist:
    path = work / ("labels-" + source.name)
    before = checksum(source)
    sp.run([binary, "deep", source, "--map", path], check=True, cwd=work, capture_output=True)
    check_sky(source, path)
    assert checksum(source) == before
made = np.zeros_like(mask)
for r in doc["regions"]:
    for row, left, right in r["runs"]:
        made[row - 1, left - 1 : right] = 1 if r["sign"] == "positive" else 2
assert np.array_equal(made, np.where(mask == 255, 0, mask))
assert all(mask[cy - 1, cx - 1] == label for cx, cy, label in targets)
for b in (1, 3):
    sp.run(
        [
            binary,
            "view",
            field,
            "--deep",
            "layer.json",
            "--bin",
            str(b),
            "--offline",
            "--no-open",
            "-o",
            f"layer-{b}.html",
        ],
        cwd=work,
        check=True,
    )

if a.native:
    script = Path(__file__).resolve().parents[1] / "reader-ab" / "window.py"
    spec = importlib.util.spec_from_file_location("window", script)
    window = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(window)
    (work / "query.py").write_text("#!/bin/sh\ntouch queried\nexit 1\n")
    (work / "query.py").chmod(0o755)
    with window.viewer(work, binary, field, "live", "--deep", "layer.json", "--offline") as (proc, log):
        wid = window.wait_for(lambda: window.window_of(proc), "no window", 30)
        window.wait_for(lambda: "window is ready" in log.read_text(), "no field", 30)
        time.sleep(0.65)
        window.shot(work, wid, "regions")
        raw = (work / "regions.xwd").read_bytes()
        meta = struct.unpack(">25I", raw[:100])
        assert meta[11] == 32 and meta[7] == 0
        data = np.frombuffer(raw, np.uint8, offset=meta[0] + meta[19] * 12)
        rgb = data.reshape(meta[5], meta[12] // 4, 4)[:, : meta[4], 2::-1].astype(int)
        # Find each footprint by colour in the canvas, then click at its
        # centre. Check the original FITS location through a session export.
        canvas = rgb[100:740, 100:815]
        for j, (cx, cy, label) in enumerate(targets):
            r, g, b = canvas[:, :, 0], canvas[:, :, 1], canvas[:, :, 2]
            yy, xx = np.where((r - b > 65) & (r - g > 30) if label == 1 else (b - r > 65) & (g - r > 30))
            assert len(xx) > 500, (len(xx), label)

            def action(*args):
                sp.run(["xdotool", *map(str, args)], check=True, timeout=4)
                time.sleep(0.24)

            action("windowfocus", wid)
            action("mousemove", "--window", wid, 100 + int(np.median(xx)), 100 + int(np.median(yy)))
            action("click", "1")
            window.shot(work, wid, f"sign-{label}")
            action("key", "--clearmodifiers", "ctrl+s")
            path = work / ("diffuse.session" + (f"-{j}" if j else "") + ".json")
            window.wait_for(lambda path=path: path.exists() and path.stat().st_size, "no session")
            tx, ty = json.loads(path.read_text())["target"]
            print("FITS", tx, ty, "map class", label)
            assert mask[round(ty) - 1, round(tx) - 1] == label
        window.close_window(wid)
        assert proc.wait(10) == 0
    assert not (work / "queried").exists()
assert sha == checksum(field)
