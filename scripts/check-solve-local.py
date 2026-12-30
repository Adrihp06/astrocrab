#!/usr/bin/env python3
"""Independent offline WCS checks. Requires Astropy and NumPy.

Run from the checkout. All working FITS files are temporary. The JSON summary
on stdout describes these generated fields and a transformed crop of COSMOS.
"""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

import numpy as np
from astropy.coordinates import SkyCoord
from astropy.io import fits
from astropy.wcs import Sip, WCS


def run(binary, target, flag, reference, output, *args, accept=True):
    cmd = [binary, "solve", target, flag, reference, "--output", output,
           "--threads", "2", "--offline", "--json", *args]
    p = subprocess.run(cmd, capture_output=True, text=True, timeout=90)
    if not accept:
        assert p.returncode and not output.exists(), (p.stdout, p.stderr)
        return p.stderr.strip()
    assert p.returncode == 0, (cmd, p.stderr)
    doc = json.loads(p.stdout)
    assert doc["status"] == "solved"
    assert doc["output"]["sha256"] == hashlib.sha256(output.read_bytes()).hexdigest()
    assert doc["input"]["sha256"] == hashlib.sha256(target.read_bytes()).hexdigest()
    assert doc["quality"]["absolute_error_arcsec"] is None
    return doc


def compare(path, xy, truth, expected, doc, limit):
    with fits.open(path, checksum=True) as hdus:
        hdus.verify("exception")
        assert len(hdus) == 1
        assert np.array_equal(hdus[0].data, expected, equal_nan=True)
        measured = WCS(hdus[0].header).all_pix2world(xy, 1)
    errors = SkyCoord(truth, unit="deg").separation(SkyCoord(measured, unit="deg")).arcsec
    result = {"grid_points": len(errors), "rms_arcsec": float(np.sqrt(np.mean(errors**2))),
              "max_arcsec": float(errors.max()), "projection": doc["wcs"]["projection"],
              "held_out_rms_arcsec": doc["quality"]["held_out_rms_arcsec"],
              "fit_stars": doc["quality"]["fit_stars"], "held_out": doc["quality"]["held_out"]}
    assert result["max_arcsec"] < limit, result
    return result


def synthetic(binary, folder, seed, parity, quadratic):
    rng = np.random.default_rng(seed)
    nx, ny = 768, 640
    w = WCS(naxis=2)
    w.wcs.crval = [359.997, 80.4]
    w.wcs.crpix = [(nx+1)/2, (ny+1)/2]
    angle = rng.uniform(-np.pi, np.pi)
    c, s = np.cos(angle), np.sin(angle)
    w.wcs.cd = 0.715/3600 * np.array([[parity*c, -s], [parity*s, c]])
    w.wcs.ctype = ["RA---TAN", "DEC--TAN"]
    if quadratic:
        w.wcs.ctype = ["RA---TAN-SIP", "DEC--TAN-SIP"]
        a, b = np.zeros((2, 3, 3))
        a[2, 0], a[1, 1], b[0, 2] = 8.5e-6, -2.0e-6, -9.1e-6
        w.sip = Sip(a, b, None, None, w.wcs.crpix)

    xy = []
    while len(xy) < 112:
        p = rng.uniform([15, 15], [nx-15, ny-15])
        if all(np.linalg.norm(p-q) > 22 for q in xy):
            xy.append(p)
    data = rng.normal(1001, 2.8, (ny, nx))
    for x, y in xy:
        i, j = int(x-1), int(y-1)
        region = np.s_[j-8:j+9, i-8:i+9]
        v, u = np.mgrid[region]
        dist = (u+1-x)**2 + (v+1-y)**2
        data[region] += rng.uniform(260, 1400)*np.exp(-dist/(2*1.35**2))
    data[48:52, 4] = np.nan
    # Inherit exposure metadata from the primary. Retain all bits in the
    # second f64 plane. Discard the intentionally wrong spatial solution.
    primary = fits.PrimaryHDU()
    primary.header.update(EXPTIME=43.2, FILTER="r", INSTRUME="Mock camera",
                          SATURATE=55000, GAIN=3.0, TELESCOP="Test", BUNIT="adu")
    primary.header["MJD-OBS"] = 59004.3
    ext = fits.ImageHDU(np.stack([np.zeros_like(data), data]))
    ext.header.update(CTYPE1="RA---TAN", CTYPE2="DEC--TAN", CRVAL1=170., CRVAL2=10.,
                      CRPIX1=20., CRPIX2=20., CDELT1=0.2, CDELT2=0.2, CTYPE3="TIME")
    target = folder / "target.fits"
    fits.HDUList([primary, ext]).writeto(target, checksum=True)
    truth = w.all_pix2world(np.array(xy), 1)
    # One in eight catalogue entries is unrelated and order carries no flux information.
    rows = truth.copy()
    rows[::8] = w.all_pix2world(rng.uniform([1, 1], [nx, ny], (len(rows[::8]), 2)), 1)
    rng.shuffle(rows)
    cat = folder / "stars.csv"
    with cat.open("x", encoding="utf-8", newline="") as stream:
        writer = csv.writer(stream)
        writer.writerow(["name", "ra", "dec", "kind"])
        for i, (ra, dec) in enumerate(rows):
            writer.writerow([f"Star {i}", ra, dec, "star"])
    out = folder / "solved.fits"
    doc = run(binary, target, "--catalogue", cat, out, "--part", "1", "--plane", "2")
    assert doc["wcs"]["parity"] == parity
    assert doc["wcs"]["projection"] == ("TAN-SIP" if quadratic else "TAN")
    h = fits.getheader(out)
    for key in ["FILTER", "BUNIT", "MJD-OBS", "GAIN", "EXPTIME", "INSTRUME", "TELESCOP", "SATURATE"]:
        assert h[key] == primary.header[key]
    assert "CTYPE3" not in h and "CHECKSUM" not in h and h["BITPIX"] == -64
    grid = np.mgrid[1:nx:17j, 1:ny:17j].reshape(2, -1).T
    return compare(out, grid, w.all_pix2world(grid, 1), data, doc, 0.10)


def cosmos(binary, folder):
    original = Path(__file__).resolve().parents[1] / "site" / "sky.fits"
    image, h = fits.getdata(original, header=True)
    data = np.rot90(image)
    target = folder / "rotated.fits"
    fits.writeto(target, data)
    out = folder / "restored.fits"
    doc = run(binary, target, "--reference", original, out)
    grid = np.mgrid[1:256:13j, 1:256:13j].reshape(2, -1).T
    ref = np.column_stack((257-grid[:, 1], grid[:, 0]))
    return compare(out, grid, WCS(h).all_pix2world(ref, 1), data, doc, 0.005)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--scratch", type=Path, default=Path.home()/".cache")
    args = parser.parse_args()
    args.scratch.mkdir(parents=True, exist_ok=True)
    binary = args.binary.resolve(strict=True)
    with tempfile.TemporaryDirectory(dir=args.scratch, prefix="plate-") as work:
        result = {"cosmos_rotation_same_samples": cosmos(binary, Path(work))}
        for n in range(4):
            path = Path(work)/str(n)
            path.mkdir()
            result[f"synthetic_{n}"] = synthetic(binary, path, 2390+n, (-1)**n, n >= 2)
        result["unrelated_fields"] = run(binary, Path(work)/"rotated.fits", "--catalogue",
                                         Path(work)/"1"/"stars.csv", Path(work)/"null.fits", accept=False)
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
