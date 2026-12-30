#!/usr/bin/env python3
"""Independent field checks. Supply an executable and a fresh work directory.

Requires Astropy, NumPy and SciPy. Makes no network requests. Checks the
four-arcsecond association near both celestial poles against an independent
projection, the extrapolation flags against Qhull and the whole candidate
list against spherical all-pairs distances. Also exercises catalogue clutter,
a geometrically unrelated field and two badly sampled reference catalogues.
"""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import subprocess

from astropy.coordinates import SkyCoord
from astropy.io import fits
from astropy.wcs import WCS
import numpy as np
from scipy.spatial import ConvexHull

from field_lesson import generate, stars_file


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check(binary, output):
    output.mkdir(parents=True, exist_ok=False)
    generate(output)
    original = output / "target.fits"
    before = sha(original)
    truth = json.loads((output / "truth.json").read_text())
    xy = np.array([(t["x"], t["y"]) for t in truth])
    mag = [t["mag"] for t in truth]
    rng = np.random.default_rng(42)
    results = {}

    def run(*args, reject=False):
        result = subprocess.run([binary, *args, "--offline", "--threads", "1"],
                                cwd=output, text=True, capture_output=True, timeout=180)
        if reject:
            assert result.returncode == 1, (args, result.stderr, result.returncode)
        else:
            assert result.returncode == 0, (args, result.stderr, result.returncode)
        return result

    for name, dec in (("north", 89.9999), ("south", -89.999), ("clutter", 36.85),
                      ("unrelated", 36.85), ("left", 36.85), ("strip", 36.85)):
        w = WCS(naxis=2)
        w.wcs.ctype = ["RA---TAN", "DEC--TAN"]
        w.wcs.crval = [359.999, dec]
        w.wcs.crpix = [512.5, 400.5]
        w.wcs.cd = np.array([[-1.2, .9], [.9, 1.2]]) / 3600.
        world = w.all_pix2world(xy, 1)
        rows = [(f"T{i}", r, d, m, "r", "Lesson") for i, ((r, d), m) in enumerate(zip(world, mag))]
        if name == "unrelated":
            rows.clear()
        if name in {"clutter", "unrelated"}:
            rand = rng.uniform([1., 1.], [1024., 800.], size=(3000, 2))
            rows += [(f"G{i}", r, d, 17., "r", "Lesson") for i, (r, d) in enumerate(w.all_pix2world(rand, 1))]
        if name == "left":
            rows = [r for (x, y), r in zip(xy, rows) if x < 460.]
        if name == "strip":
            rows = [r for (x, y), r in zip(xy, rows) if 350. < y < 460.]
        stars_file(output / f"{name}.csv", rows)
        reject = name in {"unrelated", "left", "strip"}
        # The lesson also ships left.fits and right.fits as valid references.
        target = f"rejected-{name}.fits" if reject else f"{name}.fits"
        assert not (output / target).exists() and not (output / f"{name}.json").exists()
        run("solve", original.name, "--catalogue", f"{name}.csv", "--output", target,
            "--report", f"{name}.json", reject=reject)
        if reject:
            assert not (output / target).exists() and not (output / f"{name}.json").exists()
            results[name] = {"rejected": True, "reference_rows": len(rows)}
            continue

        proof = json.loads((output / f"{name}.json").read_text())
        solved = WCS(fits.getheader(output / f"{name}.fits"))
        err = SkyCoord(world, unit="deg").separation(SkyCoord(solved.all_pix2world(xy, 1), unit="deg")).arcsec
        assert err.max() < 0.2
        assert np.array_equal(fits.getdata(original), fits.getdata(output / f"{name}.fits"))
        fit = np.array([(r["x"], r["y"]) for r in proof["matches"] if r["role"] == "fit"])
        # Pick an outer source and an inner one. Move each catalogue position
        # four arcseconds from its measured centroid to test the default radius.
        run("field", f"{name}.fits", "--solution", f"{name}.json", "--report", f"{name}-bare.json", "--limit", "0")
        bare = json.loads((output / f"{name}-bare.json").read_text())
        scale = bare["image"]["arcsec_per_pixel"]
        radius = bare["settings"]["match_radius_arcsec"]
        assert abs(scale - 1.5) < 0.001 and abs(radius - 4.5) < 0.003, (name, scale, radius)
        points = np.array([(d["x"], d["y"]) for d in bare["detections"]])
        hull = ConvexHull(fit)
        outside = (points @ hull.equations[:, :2].T + hull.equations[:, 2]).max(axis=1) > 0.001
        assert outside.any() and not outside.all()
        assert np.array_equal(outside, [d["extrapolated"] for d in bare["detections"]])
        selected = [int(np.flatnonzero(m)[0]) for m in (outside, ~outside)]
        probes = []
        for i in selected:
            d = bare["detections"][i]
            probes.append((f"p{i}", d["ra"], d["dec"] + 4. / 3600., 12., "J", "Probe"))
        stars_file(output / f"{name}-probe.csv", probes)
        run("field", f"{name}.fits", "--solution", f"{name}.json", "--catalogue", f"{name}-probe.csv",
            "--report", f"{name}-field.json", "--csv", f"{name}-pairs.csv", "--limit", "0")
        report = json.loads((output / f"{name}-field.json").read_text())
        ds = report["detections"]
        assert report["counts"]["extrapolated"] == int(outside.sum())
        for i in selected:
            match, = ds[i]["matches"]
            assert abs(match["offset_arcsec"] - 4.) < 1e-5
            assert (match.get("sigma") is None) == bool(outside[i])
        with (output / f"{name}-pairs.csv").open(newline="", encoding="utf-8") as f:
            for d in csv.DictReader(f):
                if d["detection_id"]:
                    assert d["extrapolated"] == str(outside[int(d["detection_id"]) - 1]).lower()
        # Check the rich catalogue too. Compare sets, not just totals.
        run("field", f"{name}.fits", "--solution", f"{name}.json", "--catalogue", f"{name}.csv",
            "--report", f"{name}-full.json", "--limit", "0")
        rich = json.loads((output / f"{name}-full.json").read_text())
        entries = rich["catalogue"]["objects"]
        actual = {(d["id"], m["record_id"]) for d in rich["detections"] for m in d["matches"]}
        stars = SkyCoord([[d["ra"], d["dec"]] for d in ds], unit="deg")
        refs = SkyCoord([[r["ra"], r["dec"]] for r in entries], unit="deg")
        indices = np.nonzero(stars[:, None].separation(refs[None, :]).arcsec <= radius)
        expected = {(ds[i]["id"], entries[j]["id"]) for i, j in zip(*indices)}
        assert actual == expected and len(actual) >= 150
        results[name] = {"scale_arcsec_px": scale, "radius_arcsec": radius, "pairs": len(actual),
                         "max_error_arcsec": float(err.max()), "extrapolated": int(outside.sum()),
                         "four_arcsecond_probes": len(selected), "pair_set_matches_astropy": True}

    assert before == sha(original)
    return {"synthetic": True, "input_unchanged": True, "cases": results}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    a = parser.parse_args()
    print(json.dumps(check(a.binary.resolve(), a.output.resolve()), indent=2))
