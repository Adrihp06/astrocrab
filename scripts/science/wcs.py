"""Reproject corners of the science field and all comparison products with Astropy.
Run with the compare-stamps directory made by cargo test --test compare.
"""

import json
import sys
from pathlib import Path

import numpy as np
from astropy.io import fits
from astropy.wcs import WCS


def check_sky(source, product, shift=(0, 0)):
    before = WCS(fits.getheader(source))
    assert before.has_celestial
    with fits.open(product) as products:
        worst = 0.0
        for hdu in products:
            after = WCS(hdu.header)
            assert after.has_celestial and after.pixel_n_dim == 2
            y, x = hdu.data.shape
            points = np.array([(1, 1), (x, 1), (x, y), (1, y), ((x + 1) * 0.5, (y + 1) * 0.5)])
            back = after.all_world2pix(before.all_pix2world(points + shift, 1), 1)
            delta = np.linalg.norm(points - back, axis=1).max()
            assert delta < 1e-5, (product.name, hdu.name, delta)
            worst = max(delta, worst)
        print(product.name, len(products), "HDUs, worst round trip (px)", worst)


def compare(dir):
    source = dir / "science.fits"
    out = dir / "out"
    check_sky(source, out / "difference.fits")
    stamps = out / "stamps"
    entries = json.loads((stamps / "manifest.json").read_text())["files"]
    assert entries
    for e in entries:
        x0, y0 = e["stamp_first_pixel_in_science_image_fits"]
        check_sky(source, stamps / e["file"], (x0 - 1, y0 - 1))


if __name__ == "__main__":
    compare(Path(sys.argv[1]))
