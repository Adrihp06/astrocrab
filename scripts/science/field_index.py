#!/usr/bin/env python3
"""Exercise the actual local Astrometry.net engine with an index made from scratch.

Provide a built Astrocrab executable and an empty output folder. Needs Astropy,
NumPy and Astrometry.net's build-astrometry-index and astrometry-engine in PATH.
No catalogue download or network access.
"""
import argparse
import hashlib
import json
import shutil
import subprocess
from pathlib import Path

import numpy as np
from astropy.coordinates import SkyCoord
from astropy.io import fits
from astropy.wcs import WCS

from field_lesson import generate


def digest(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def check(binary, folder):
    generate(folder, index_inputs=True)
    (folder / "index").mkdir()
    with (folder / "index.log").open("x") as out:
        subprocess.run(["build-astrometry-index", "-i", "stars.fits", "-o", "index/index-5404.fits", "-P", "4",
                        "-S", "MAG", "-r", "1", "-E", "-M", "-t", str(folder)], cwd=folder, check=True,
                       stdout=out, stderr=subprocess.STDOUT, timeout=180)
    original = digest(folder / "target.fits")
    base = [str(binary), "solve", "target.fits", "--offline", "--threads", "1", "--output", "blind.fits",
            "--report", "blind.json", "--index-dir"]
    (folder / "empty").mkdir()
    bad = subprocess.run([*base, "empty"], cwd=folder, timeout=120, capture_output=True)
    assert bad.returncode != 0 and not (folder / "blind.fits").exists() and not (folder / "blind.json").exists()
    subprocess.run([*base, "index"], cwd=folder, timeout=120, check=True)
    report = json.loads((folder / "blind.json").read_text())
    reference = report["reference"]
    assert reference["kind"] == "index" and not reference["external_wcs_used"]
    q = report["quality"]
    assert reference["held_out_submitted"] == 0
    assert reference["submitted_centroids"] == q["detections_considered"] - q["detections_considered"] // 4
    assert q["held_out"] >= 12 and q["held_out_rms_arcsec"] < 0.3 and q["absolute_error_arcsec"] is None
    assert digest(folder / "target.fits") == original == report["input"]["sha256"]
    solved = folder / "blind.fits"
    assert np.array_equal(fits.getdata(solved), fits.getdata(folder / "target.fits"))
    assert digest(solved) == report["output"]["sha256"]
    stars = json.loads((folder / "truth.json").read_text())
    target = SkyCoord([s["ra"] for s in stars], [s["dec"] for s in stars], unit="deg")
    got = SkyCoord(*WCS(fits.getheader(solved)).all_pix2world([s["x"] for s in stars],
                                                             [s["y"] for s in stars], 1), unit="deg")
    err = target.separation(got).arcsec
    result = {"synthetic": True, "fit": q["fit_stars"], "held": q["held_out"], "input_stars": len(stars),
              "rms_held_arcsec": q["held_out_rms_arcsec"], "max_truth_arcsec": float(err.max()),
              "identical_pixels": True, "empty_index_rejected": True}
    assert result["max_truth_arcsec"] < 0.2
    # An independently validated but incompatible hypothesis must never be
    # accepted just because its file is the first index in the directory.
    twin = folder / "test [index] with spaces"
    twin.mkdir()
    first = folder / "index/index-5404.fits"
    shutil.copyfile(first, twin / "index-5404.fits")
    shutil.copyfile(first, twin / "index-5405.fits")
    alternate = [str(binary), "solve", "target.fits", "--offline", "--threads", "1",
                 "--output", "twin.fits", "--report", "twin.json", "--index-dir", twin.name]
    subprocess.run(alternate, cwd=folder, timeout=215, check=True)
    again = json.loads((folder / "twin.json").read_text())
    assert again["reference"]["search_orders"] == 2
    assert again["reference"]["sha256"] == reference["sha256"]
    assert digest(folder / "twin.fits") == report["output"]["sha256"]
    result["stable_coordinates_and_fits"] = True
    with fits.open(folder / "stars.fits") as hdus:
        hdus[1].data["RA"] = (hdus[1].data["RA"] + 70) % 360
        hdus.writeto(folder / "other-sky.fits")
    mirror = folder / "rival"
    mirror.mkdir()
    shutil.copyfile(first, mirror / "index-5404.fits")
    with (folder / "other-sky.log").open("x") as out:
        subprocess.run(["build-astrometry-index", "-i", "other-sky.fits", "-o", "rival/index-5405.fits", "-P", "4",
                        "-S", "MAG", "-r", "1", "-E", "-M", "-t", str(folder)], cwd=folder, check=True,
                       stdout=out, stderr=subprocess.STDOUT, timeout=180)
    rival = [str(binary), "solve", "target.fits", "--offline", "--threads", "1", "--output", "rival.fits",
             "--report", "rival.json", "--index-dir", mirror.name]
    competing = subprocess.run(rival, cwd=folder, timeout=215, capture_output=True)
    assert competing.returncode != 0 and b"Ambiguous field" in competing.stderr, competing.stderr
    assert not (folder / "rival.fits").exists() and not (folder / "rival.json").exists()
    assert digest(folder / "target.fits") == original
    result["conflicting_index_rejected"] = True
    print(json.dumps(result, indent=2))
    (folder / "checks.json").write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    check(args.binary.resolve(), args.out.resolve())
