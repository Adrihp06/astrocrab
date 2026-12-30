#!/usr/bin/env python3
"""Offline check and comparison exercise. Pass an Astrocrab binary and a NEW output folder.
Requires Astropy, NumPy, SciPy and Pillow. No catalogue or survey is contacted.
"""
import base64
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
import sys

import numpy as np
from astropy.io import fits
from astropy.wcs import WCS
from PIL import Image
from scipy.ndimage import map_coordinates

binary = Path(sys.argv[1]).resolve(strict=True)
work = Path(sys.argv[2]).resolve()
work.mkdir()
rng = np.random.default_rng(128)
stars = rng.uniform((-10, -10), (780, 530), (320, 2))
brightness = 45 + 630 * rng.random(len(stars))**4
colour = rng.uniform(.25, 1.65, len(stars))
size = (512, 768)


def coords(angle, scale, mirror):
    sky = WCS(naxis=2)
    a = np.deg2rad(angle)
    c, s = np.cos(a), np.sin(a)
    sky.wcs.ctype = ["RA---TAN", "DEC--TAN"]
    sky.wcs.crval = [359.997, 23.2]
    sky.wcs.crpix = [384.5, 256.5]
    sky.wcs.cd = np.array([[-mirror*c, s], [mirror*s, c]]) * scale / 3600.
    return sky


def exposure(name, sky, band, date, ratio):
    # Evaluate a common sky model at each detector centre. Change colours
    # and add a compact source in the second band, leaving all stars fixed.
    y, x = np.indices(size, dtype=float)
    u, v = base.all_world2pix(*sky.all_pix2world(x, y, 0), 0)
    dx, dy = u-380, v-252
    r = np.hypot(dx, dy * 1.45)
    a = np.arctan2(dy * 1.45, dx)
    arms = (1 + np.cos(a*2 - 4.7*np.log1p(r/8)))**2
    data = rng.normal(1000, 3.2, size) + 580*np.exp(-r/14) + np.exp(-r/68)*(25+ratio*16*arms)
    for (sx, sy), f, k in zip(stars, brightness, colour):
        i, j = np.round(sky.all_world2pix(*base.all_pix2world(sx, sy, 0), 0)).astype(int)
        if not (-15 < i < size[1]+15 and -15 < j < size[0]+15):
            continue
        box = np.s_[max(j-15,0):j+16, max(i-15,0):i+16]
        d2 = (u[box]-sx)**2+(v[box]-sy)**2
        data[box] += f * (k if ratio else 1.) * (np.exp(-d2/5.) + .06*np.exp(-d2/45))
    if ratio:
        data += 850*np.exp(-((u-452)**2+(v-281)**2)/6)
    h = sky.to_header()
    h["FILTER"], h["DATE-OBS"], h["OBJECT"] = band, date, "Synthetic field"
    fits.writeto(work / name, data.astype("f4"), h)
    return data.astype("f4")


base = coords(0, 1., 1)
other = coords(26, 1.19, -1)
exposure("simulation-r.fits", base, "r", "2014-03-01T04:20:00", 0)
pixels = exposure("simulation-g.fits", other, "g", "2024-03-01T02:05:00", 1)
paths = sorted(work.glob("*.fits"))
digests = [hashlib.sha256(p.read_bytes()).digest() for p in paths]
for stretch in ("minmax", "auto"):
    out = work / (stretch + ".html")
    subprocess.run([binary, "view", paths[-1].name, "--overlay", paths[0].name, "--stretch", stretch,
                    "--no-open", "--offline", "-o", out.name], check=True, cwd=work)
assert digests == [hashlib.sha256(p.read_bytes()).digest() for p in paths]
page = (work / "minmax.html").read_text()
model = json.loads(re.search(r'<script type="application/json" id="data">(.*?)</script>', page, re.S)[1])
row = model["overlays"][0]
assert "2014-03-01" in model["primary_label"] and "2024-03-01" in row["label"]
image = np.asarray(Image.open(io.BytesIO(base64.b64decode(row["picture"]["png"]))).convert("LA"))[::-1]
y, x = np.indices(size, dtype=float)
i, j = other.all_world2pix(*base.all_pix2world(x, y, 0), 0)
reference = map_coordinates(pixels, [j, i], order=1, mode="constant", cval=np.nan)
good = np.isfinite(reference)
assert np.all((image[:,:,1] == 255) == good)
assert abs(row["coverage"] - good.mean()) < 1e-8
r = reference[good].astype(float)
expected = np.rint(255 * (r-r.min()) / np.ptp(r))
err = np.abs(image[:,:,0][good] - expected)
assert err.max() <= 1
print(f"{good.sum()} valid pixels, {good.size-good.sum()} masked. Max grey difference {err.max()}/255.")
