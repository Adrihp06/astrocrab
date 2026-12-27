"""Build the small synthetic observing run used in the English manual.

The recipe, targets and sky coordinates are fictional. All program calls
work with files on this computer. Nothing queries a service.
"""

import argparse
import csv
import json
import shutil
import subprocess as sp
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

import numpy as np
from astropy.io import fits
from astropy.wcs import WCS
from fields import checksum, header

N = 208
POINTING = (150.0, 2.0)
DITHERS = ((0, 0), (7, -4), (-5, 8), (10, 7), (-8, -9))
DIPS = (1.0, 1.0, 1.0, 0.75, 0.75)
SKY = 1200
EXAMPLE = Path(__file__).resolve().parents[2] / "site" / "examples"


def generate(work):
    rng = np.random.default_rng(913)
    night = work / "night"
    night.mkdir()
    x0 = y0 = N // 2
    stars = np.array([(x, y) for x in range(31, 184, 48) for y in range(31, 184, 48)], dtype=float)
    stars += rng.uniform(-5.0, 5.0, stars.shape)
    stars = stars[np.linalg.norm(stars - [x0, y0], axis=1) > 32]
    standard = header(N, 1.0, name="Practice")
    standard["CRVAL1"], standard["CRVAL2"] = POINTING
    sky = WCS(standard).all_pix2world(stars, 0)
    fluxes = rng.uniform(6800, 30000, len(stars))
    references = []
    for j, (ra, dec) in enumerate(sky):
        references.append((f"Fixed {j + 1}", f"{ra:.10f}", f"{dec:.10f}", "star"))
    for name, rows in [("catalogue", references), ("comparison", [references[j] for j in (0, 2, -3, -1)])]:
        with (work / f"{name}.csv").open("w", newline="") as file:
            csv.writer(file, lineterminator="\n").writerows([("name", "ra", "dec", "kind"), *rows])
    yy, xx = np.mgrid[:N, :N]
    for k, (dx, dy) in enumerate(DITHERS):
        image = rng.normal(SKY, 5.0, (N, N))
        response = (0.92, 1.0, 0.84, 1.08, 0.88)[k]
        sigma = 1.38 + 0.015 * k

        def add(x, y, flux, img=image, scale=response, s=sigma, i=dx, j=dy):
            img += (
                flux
                * scale
                / (2 * np.pi * s * s)
                * np.exp(-0.5 * ((xx - x - i) ** 2 + (yy - y - j) ** 2) / (s * s))
            )

        for (x, y), flux in zip(stars, fluxes):
            add(x, y, flux)
        add(x0, y0, 16000 * DIPS[k])
        add(59 + k * 8, 54, 6800)
        if k == 1:
            image[121, 98] = SKY + 12000
        hdr = header(N, 1.0, k, dx, dy, "Practice")
        hdr["OBJECT"] = "Synthetic practice field"
        hdr["EXPID"] = f"practice-{k + 1}"
        hdr["CRVAL1"], hdr["CRVAL2"] = POINTING
        hdr["BUNIT"] = "adu"
        hdr["FILTER"] = "r"
        hdr["GAIN"] = 1000.0
        fits.writeto(night / f"{k + 1:02}.fits", np.rint(image).astype("i2"), hdr)
    (work / "README.txt").write_text(
        "Astrocrab practice run\n\nFive synthetic exposures with invented coordinates, times and gain.\n"
        "The coordinate (150, +2) is deliberately missing from catalogue.csv.\n"
        "The target dims to 75% for exposures 4 and 5. All comparison stars stay constant.\n"
        "A bright spot moves by eight pixels per exposure. Exposure 2 has one single-pixel hit.\n"
        "The gain suppresses source shot noise to isolate the background term in this exercise.\n"
        "Run the instructions from the containing directory. Keep FITS files in night/.\n"
        "Use --offline in the viewer. Do not query or submit these fictional objects.\n\n"
        "https://astrocrab.adrihp.dev/manual/night\n",
        encoding="ascii",
    )
    entries = sorted(night.glob("*.fits")) + [
        work / "README.txt",
        work / "catalogue.csv",
        work / "comparison.csv",
    ]
    with ZipFile(work / "night.zip", "x", compression=ZIP_DEFLATED) as out:
        for path in entries:
            item = ZipInfo("practice/" + path.relative_to(work).as_posix(), (2025, 1, 3, 2, 0, 0))
            item.external_attr = 0o100644 << 16
            out.writestr(item, path.read_bytes(), compress_type=ZIP_DEFLATED)
    return entries


def test(binary, work):
    def run(*cmd):
        res = sp.run([binary, *cmd], check=False, cwd=work, capture_output=True, text=True)
        if res.returncode not in (0, 2):
            raise RuntimeError((cmd, res.returncode, res.stderr[:500]))
        print(" ".join(cmd), res.returncode)
        return res

    run(
        "investigate",
        "night",
        "--catalogue",
        "catalogue.csv",
        "--review",
        "--csv",
        "candidates.csv",
        "--report",
        "evidence.json",
    )
    doc = json.loads((work / "evidence.json").read_text())
    print("counts", doc["counts"], "review", doc["for_review"])
    for row in doc["positions"]:
        if row["review"]:
            print("review", row["ra"], row["dec"], row["state"])
    run(
        "photometry",
        "night",
        "--sky",
        "150",
        "2",
        "--references",
        "comparison.csv",
        "--radius",
        "5",
        "--csv",
        "curve.csv",
        "--report",
        "curve.json",
    )
    phot = json.loads((work / "curve.json").read_text())
    ratios = [p["relative_flux"] for p in phot["points"]]
    print("relative flux", ratios)
    run("view", "night/01.fits", "--catalogue", "catalogue.csv", "--offline", "--no-open", "-o", "first.html")
    assert len(phot["points"]) == 5 and np.allclose(ratios, DIPS, atol=0.025)
    assert doc["eligible"] == 5 and doc["for_review"] == 1 and doc["counts"].get("motion", 0) >= 1
    row = next(row for row in doc["positions"] if row["review"])
    assert np.hypot(row["ra"] - POINTING[0], row["dec"] - POINTING[1]) * 3600 < 0.1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument(
        "--install", action="store_true", help="Copy the checked practice ZIP to site/examples"
    )
    args = parser.parse_args()
    args.out.mkdir(parents=True)
    inputs = generate(args.out)
    before = [checksum(p) for p in inputs]
    test(args.binary.resolve(strict=True), args.out)
    assert before == [checksum(p) for p in inputs]
    with ZipFile(args.out / "night.zip") as zipped:
        assert len(zipped.namelist()) == len(inputs)
        for file in inputs:
            assert zipped.read("practice/" + file.relative_to(args.out).as_posix()) == file.read_bytes()
    if args.install:
        shutil.copyfile(args.out / "night.zip", EXAMPLE / "night.zip")


if __name__ == "__main__":
    main()
