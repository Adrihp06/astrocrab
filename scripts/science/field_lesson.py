#!/usr/bin/env python3
"""Build a self-contained sky for learning and testing the Field workflow.

Truth comes from Astropy, independently of Astrocrab. Synthetic data only.
The target crosses RA = 0, has no sky solution and contains unrelated detections.
The second exposure has different pointing, scale, orientation, parity, PSF and noise.
"""
import argparse
import csv
import json
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

import numpy as np
from astropy.io import fits
from astropy.table import Table
from astropy.wcs import WCS


def projection(width, height, ra, dec, scale, tilt, mirror):
    sky = WCS(naxis=2)
    sky.wcs.crpix = [(width + 1) / 2, (height + 1) / 2]
    sky.wcs.crval = [ra, dec]
    c, s = np.cos(np.radians(tilt)), np.sin(np.radians(tilt))
    sky.wcs.cd = scale / 3600 * np.array([[c * mirror, -s], [s * mirror, c]])
    sky.wcs.ctype = ["RA---TAN", "DEC--TAN"]
    sky.wcs.radesys = "ICRS"
    return sky


def image(shape, stars, rng, sigma, factor=1.0):
    a = rng.normal(1000, 4.5, shape)
    for x, y, mag in stars:
        i, j = round(x - 1), round(y - 1)
        if not (9 <= i < shape[1] - 9 and 9 <= j < shape[0] - 9):
            continue
        r = (slice(j - 9, j + 10), slice(i - 9, i + 10))
        yy, xx = np.mgrid[r]
        expected = 3200 * factor * 10 ** ((11 - mag) / 2.5) * np.exp(
            -((xx + 1 - x)**2 + (yy + 1 - y)**2) / (2 * sigma**2))
        a[r] += rng.poisson(expected * 4) / 4
    return np.rint(a).astype(np.int16)


def stars_file(path, rows):
    with path.open("x", encoding="utf-8", newline="") as out:
        out.write("# astrocrab-cone 359.979 36.85 2000\n")
        writer = csv.writer(out, lineterminator="\n")
        writer.writerow(["name", "ra", "dec", "kind", "mag", "band", "source", "error_arcsec"])
        for name, ra, dec, mag, band, source in rows:
            writer.writerow([name, f"{ra % 360:.10f}", f"{dec:.10f}", "star", f"{mag:.3f}", band, source, 0.1])


def generate(folder, index_inputs=False, seed=121522):
    rng = np.random.default_rng(seed)
    folder.mkdir(exist_ok=True, parents=True)
    tw, th, rw, rh = 1024, 800, 1112, 1024
    target = projection(tw, th, 359.979, 36.85, 1.5, 28.5, -1.0)
    ref = projection(rw, rh, 0.023, 36.84, 1.8, -14.1, 1.0)
    xy = [(508.52, 399.55), (273.16, 554.75), (361.41, 214.21)]
    while len(xy) < 169:
        x, y = rng.uniform([22, 22], [tw - 22, th - 22])
        if min((x - px)**2 + (y - py)**2 for px, py in xy) >= 21**2:
            xy.append((float(x), float(y)))
    mags = np.r_[10.1, 11.07, 11.46, rng.uniform(10.6, 14.15, len(xy) - 3)]
    stars = [(*p, mag) for p, mag in zip(xy, mags)]
    sky = target.all_pix2world(np.array(xy), 1)
    # Six sources missing in the reference include the third test position.
    missing = {2, 13, 51, 101, 114, 139}
    rows, reference, truth = [], [], []
    for i, ((x, y, mag), (ra, dec)) in enumerate(zip(stars, sky)):
        entry = {"id": i + 1, "x": x, "y": y, "ra": ra, "dec": dec, "mag": mag,
                 "present": i not in missing}
        truth.append(entry)
        if i in missing:
            continue
        dra, ddec = rng.normal(0, 0.05, 2) / 3600
        rows.append((f"Atlas {i + 1:03d}", ra + dra / .8, dec + ddec, mag, "r", "Synthetic Atlas"))
        u, v = ref.all_world2pix([[ra, dec]], 1)[0]
        reference.append((u, v, mag + rng.normal(0, 0.06)))
    for i in range(13):
        rx, ry = rng.uniform([20, 20], [rw - 20, rh - 20])
        mag = rng.uniform(11, 14)
        reference.append((rx, ry, mag))
        ra, dec = ref.all_pix2world([[rx, ry]], 1)[0]
        rows.append((f"Ref {i + 1:03d}", ra, dec, mag, "r", "Synthetic Atlas"))
    rows.sort(key=lambda t: t[3])
    stars_file(folder / "atlas.csv", rows)
    # Independent records for a subset, one intentionally confused pair in the same list.
    others = [(f"Infrared {i + 1:03d}", r + 0.09 / 3600, d - 0.05 / 3600, mags[i] - .36, "J", "Synthetic IR")
              for i, (r, d) in enumerate(sky) if i not in missing and (i % 3 == 0 or i == 1)]
    others.append(("Infrared 002 B", sky[1][0] - 0.6 / 3600, sky[1][1] + .02 / 3600,
                   mags[1] + .52, "J", "Synthetic IR"))
    stars_file(folder / "infrared.csv", others)
    stars_file(folder / "blue.csv", [(f"Blue {i + 1:03d}", r - 0.08 / 3600, d + .09 / 3600,
                                     mags[i] + .23, "B", "Synthetic Blue")
                                    for i, (r, d) in enumerate(sky) if i not in missing and i % 4 == 0])
    data = image((th, tw), stars, rng, 1.45)
    def write(name, pixels, wcs=None):
        h = fits.Header() if wcs is None else wcs.to_header()
        h.update(OBJECT="Simulated field", DATE_OBS="2026-01-05T05:10:14", EXPTIME=60.0,
                 BUNIT="adu", GAIN=4.0, FILTER="r")
        h.rename_keyword("DATE_OBS", "DATE-OBS")
        if name in ("reference", "left", "right"):
            h["DATE-OBS"] = "2025-11-05T05:10:14"
        fits.writeto(folder / (name + ".fits"), pixels, header=h)
    write("target", data)
    write("reference", image((rh, rw), reference, rng, 1.26, 1.25), ref)
    write("offset", data, projection(tw, th, 359.986, 36.848, 1.5, 28.5, -1))
    # Two independent simulated exposures. Each covers only one side of
    # the target. Their common central strip fixes the link between them.
    # This leaves the original draws and source numbers unchanged.
    for name, shift in [("left", 24), ("right", -424)]:
        tile = target.deepcopy()
        tile.wcs.crpix += [shift, 20]
        visible = [(x + shift, y + 20, mag) for i, (x, y, mag) in enumerate(stars) if i not in missing]
        write(name, image((840, 624), visible, rng, 1.53), tile)
    (folder / "truth.json").write_text(json.dumps(truth, indent=2) + "\n")
    if index_inputs:
        Table(rows=sorted(((r % 360, d, m) for _, r, d, m, _, _ in rows), key=lambda t: t[2]),
              names=("RA", "DEC", "MAG")).write(folder / "stars.fits")
        Table(rows=sorted(stars, key=lambda t: t[2]), names=("X", "Y", "MAG")).write(folder / "points.fits")


def package(folder, filename):
    """Only synthetic inputs. Stable timestamps and file permissions for repeat builds."""
    readme = """Astrocrab | Plate solving and whole-field matching

These files contain simulated stars and noise. No survey data or network access required.
Use the desktop build from this checkout. From this folder, run

astrocrab view target.fits --analyse --offline --catalogue atlas.csv --catalogue infrared.csv --catalogue blue.csv

In Objects, search for d12. Inspect the three catalogue entries and their bands.
Open Discover to inspect five synthetic omissions. The sixth (d163) is outside
the check stars. All three lists declare the same synthetic query cone.
Compare the two possible positions for d127. In Astrometry, find the fit boundary.
The target has no WCS. offset.fits has the same pixels with a displaced WCS.
The reference is another simulated exposure with a known WCS and different orientation.
To transfer its positions instead of fitting the atlas, run

astrocrab view target.fits --reference reference.fits --offline --catalogue atlas.csv

The two smaller exposures each cover part of the target. Use their common stars together.

astrocrab view target.fits --reference left.fits --reference right.fits --offline --catalogue atlas.csv

See the Field lesson in the manual for the CLI, progress, controls and limitations.
Source: scripts/science/field_lesson.py, seed 121522. Synthetic training material only.
"""
    with ZipFile(filename, "x", compression=ZIP_DEFLATED) as out:
        for name in ("README.txt", "target.fits", "offset.fits", "reference.fits",
                     "left.fits", "right.fits", "atlas.csv", "infrared.csv", "blue.csv"):
            info = ZipInfo("field/" + name)
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            data = readme.encode("utf-8") if name == "README.txt" else (folder / name).read_bytes()
            out.writestr(info, data, compress_type=ZIP_DEFLATED, compresslevel=9)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--index-inputs", action="store_true", help="Also write two FITS tables for a local solver")
    parser.add_argument("--seed", type=int, default=121522)
    parser.add_argument("--archive", type=Path, help="Create a new ZIP of the standard field lesson")
    args = parser.parse_args()
    if args.archive and args.seed != 121522:
        parser.error("--archive requires the default seed")
    generate(args.out, args.index_inputs, args.seed)
    if args.archive:
        package(args.out, args.archive)
