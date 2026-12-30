#!/usr/bin/env python3
"""Offline, ordered-pair WCS recovery on four different WISE W2 exposures.

Usage: python3 scripts/science/solve_wise.py BINARY IRSA_DIRECTORY SCRATCH
Requires NumPy, SciPy and Astropy. Writes a small JSON report to stdout.
See docs/solve.md. The data are the four files of moving_real_nemesis.py.
"""
import argparse
import csv
import hashlib
import itertools
import json
from pathlib import Path
import subprocess
import tempfile

import numpy as np
from astropy.coordinates import angular_separation
from astropy.io import fits
from astropy.utils import data
from astropy.wcs import WCS
from scipy.spatial import ConvexHull, cKDTree

# IRSA Level 1b images and the MOST tutorial positions in degrees.
# The tutorial does not specify the observer. These are comparison positions,
# never input to either the plate solution or the moving-object search.
FRAMES = [
    ("02659r140", "a21cc4408ee89d63d3d8b41cdb4159fc9485e1743da7507ae004e18d729b2d5d", 64.046492, 22.784342),
    ("02663r141", "46f41d9f2e452cd2c434777cd9e8d974018e98544ea3b5bc857769e7df5a70f7", 64.060583, 22.789849),
    ("02667r141", "43382856be465f64db4de46d65e49f2c1c669ab51d818653a3a39b9eaf24eba8", 64.074788, 22.795367),
    ("02671r140", "9aa9ef29078ee3907c0b4c3c88ccc1826d6d4376e048125781c5d48f83c7eec5", 64.089092, 22.800905),
]
# Positive allowlist. No CRVAL, RA0, approximate pointing, plate scale,
# provenance comments, detector model, distortion or reference-pixel hints.
KEEP = ("DATE_OBS", "MJD_OBS", "JD_OBS", "EXPTIME", "MAGZP", "BUNIT", "TELESCOP", "BAND")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def verify(files):
    for path, (name, sha, *_) in zip(files, FRAMES, strict=True):
        require(hashlib.sha256(path.read_bytes()).hexdigest() == sha, f"Unexpected data for {name}")


def run(binary, command, *args):
    return subprocess.run([binary, command, *args, "--threads", "2"], timeout=240, capture_output=True, text=True)


def motion(binary, files):
    p = run(binary, "moving", *files, "--observatory", "C51", "--max-rate", "100",
            "--min-frames", "4", "--control-trials", "0", "--json")
    p.check_returncode()
    rows = json.loads(p.stdout)["candidates"]
    require(len(rows) == 1 and len(rows[0]["detections"]) == 4, "Expected one four-exposure track")
    return rows[0]


def stars(binary, path):
    p = run(binary, "detect", path, "--threshold", "6")
    p.check_returncode()
    return np.array([(float(r["x"]), float(r["y"])) for r in csv.DictReader(p.stdout.splitlines())
                     if float(r["snr"]) >= 10 and float(r["ellipticity"]) <= 0.4
                     and r["flags"] in ("", "bad_pixels")])


def angular(a, b):
    return np.rad2deg(angular_separation(*np.deg2rad(a).T, *np.deg2rad(b).T)) * 3600


def stats(errors):
    require(len(errors) and np.isfinite(errors).all(), "Missing or non-finite offsets")
    return {"n": len(errors), "rms": float(np.sqrt(np.mean(errors**2))), "median": float(np.median(errors)),
            "p95": float(np.percentile(errors, 95)), "max": float(errors.max())}


def independent_pairs(first, second, wcs, reference, used, used_ref):
    # Reject every detection within three pixels of a reported association.
    # Select reciprocal neighbours with the original headers alone, never
    # clipping by any residual of the proposed solution.
    a = first[cKDTree(used).query(first)[0] > 3]
    b = second[cKDTree(used_ref).query(second)[0] > 3]
    projected = reference.all_world2pix(wcs.all_pix2world(a, 1), 1)
    dist, j = cKDTree(b).query(projected)
    reverse = cKDTree(projected).query(b)[1]
    ok = (dist < 1) & (reverse[j] == np.arange(len(a)))
    return a[ok], b[j[ok]]


def inspect(solved, solution, originals, source_lists, target, ref, track):
    old, reference = originals[target], originals[ref]
    new = WCS(fits.getheader(solved))
    require(new.wcs.radesys == old.wcs.radesys == reference.wcs.radesys == "FK5", "Unexpected frame")
    matches, q = solution["matches"], solution["quality"]
    xy = np.array([[m["x"], m["y"]] for m in matches])
    ref_xy = np.array([m["reference_xy"] for m in matches])
    held = np.array([m["role"] == "held_out" for m in matches])
    positions = reference.all_pix2world(ref_xy, 1)
    residual = angular(new.all_pix2world(xy, 1), positions)
    np.testing.assert_allclose(residual, [m["residual_arcsec"] for m in matches], atol=1e-5, rtol=0)
    require(q["held_out"] == held.sum() and q["fit_stars"] == (~held).sum(), "Incorrect match counts")
    for subset, key in [(held, "held_out_rms_arcsec"), (~held, "fit_rms_arcsec")]:
        require(abs(stats(residual[subset])["rms"] - q[key]) < 1e-5, f"Reported {key} disagrees with WCS")
    asteroid = track[target]
    for points, position in [(xy, asteroid), (ref_xy, track[ref])]:
        require(np.min(np.linalg.norm(points - position, axis=1)) > 3, "The moving object entered the fit or test")
    hull = ConvexHull(xy[~held])

    def inside(points):
        return np.all(points @ hull.equations[:, :2].T + hull.equations[:, 2] <= 1e-8, axis=-1)

    def difference(points):
        return angular(new.all_pix2world(points, 1), old.all_pix2world(points, 1))

    width, height = old.pixel_shape
    grid = np.array(np.meshgrid(np.linspace(1, width, 41), np.linspace(1, height, 41))).reshape(2, -1).T
    delta = difference(grid)
    mask = inside(grid)
    control, other = independent_pairs(source_lists[target], source_lists[ref], old, reference, xy, ref_xy)
    compared = reference.all_pix2world(other, 1)
    scale = solution["wcs"]["arcsec_per_pixel"]
    require(stats(delta[mask])["rms"] < scale, "Over a pixel RMS within measured support")
    require(len(control) >= 10, "Too few additional control pairs")
    require(stats(angular(new.all_pix2world(control, 1), compared))["rms"] < scale, "External RMS exceeds a pixel")
    return {
        "projection": solution["wcs"]["projection"], "scale_arcsec_per_pixel": scale,
        "training_coverage": q["coverage_fraction"], "fit": stats(residual[~held]),
        "held_out": stats(residual[held]), "header_at_held_out": stats(difference(xy[held])),
        "additional_original": stats(angular(old.all_pix2world(control, 1), compared)),
        "additional_solved": stats(angular(new.all_pix2world(control, 1), compared)),
        "grid_header": stats(delta), "inside_hull_header": stats(delta[mask]),
        "outside_hull_header": stats(delta[~mask]), "track_in_hull": bool(inside(asteroid)),
        "track_header": float(difference(asteroid[None, :])[0]),
    }


def compare_track(binary, files, baseline, target, solved):
    changed = list(files)
    changed[target] = solved
    recovered = motion(binary, changed)
    for before, after in zip(baseline["detections"], recovered["detections"], strict=True):
        for key in ("x", "y", "flux", "utc"):
            require(before[key] == after[key], f"Track measurement changed in {key}")
    d = recovered["detections"][target]
    observed = np.array([d["ra_deg"], d["dec_deg"]])
    return {"track_rate_arcsec_per_hour": recovered["motion"]["rate_arcsec_per_hour"],
            "track_pa_deg": recovered["motion"]["position_angle_deg"],
            "track_rms": recovered["fit"]["rms_arcsec"],
            "tutorial_offset": float(angular(observed, np.array(FRAMES[target][2:])))}


def experiment(binary, directory, work):
    files = [directory / (f[0] + "-w2-int-1b.fits") for f in FRAMES]
    verify(files)
    blind, original, sources = [], [], []
    for i, path in enumerate(files):
        values, header = fits.getdata(path, header=True)
        target = work / f"target-{i}.fits"
        fits.writeto(target, values, fits.Header([header.cards[k] for k in KEEP]))
        require(not WCS(fits.getheader(target)).has_celestial, "Target still has a WCS")
        require(values.tobytes() == fits.getdata(target).tobytes(), "Samples changed when removing WCS")
        blind.append(target)
        source = header.copy()
        source.rename_keyword("RADECSYS", "RADESYS")
        original.append(WCS(source))
        sources.append(stars(binary, path))

    baseline = motion(binary, files)
    track = np.array([[d["x"], d["y"]] for d in baseline["detections"]])
    results = {"units": "radial arcsec except fractions, counts and labelled fields",
               "original_rate_arcsec_per_hour": baseline["motion"]["rate_arcsec_per_hour"],
               "original_pa_deg": baseline["motion"]["position_angle_deg"],
               "original_track_rms": baseline["fit"]["rms_arcsec"], "pairs": []}
    accepted = set()
    for i, j in itertools.permutations(range(len(files)), 2):
        test = {"target": FRAMES[i][0], "reference": FRAMES[j][0]}
        results["pairs"].append(test)
        output = work / f"solved-{i}-{j}.fits"
        p = run(binary, "solve", blind[i], "--reference", files[j], "--output", output, "--offline", "--json")
        if p.returncode:
            why = p.stderr.strip().removeprefix("error: ")
            require(p.returncode == 1 and not output.exists() and why.startswith((
                "Ambiguous", "Insufficient field coverage", "Not enough held-out", "Held-out",
                "Too few independent stars", "No reliable common star pattern")), p.stderr)
            test.update(status="refused", reason=why)
            continue
        solution = json.loads(p.stdout)
        require(not solution["input"]["had_readable_wcs"], "Target hints reached solver")
        require(solution["reference"]["sha256"] == FRAMES[j][1], "Wrong reference")
        require(solution["quality"]["absolute_error_arcsec"] is None, "Claimed absolute accuracy")
        values, header = fits.getdata(output, header=True)
        old, prior = fits.getdata(files[i], header=True)
        require(values.shape == old.shape and values.dtype == old.dtype and values.tobytes() == old.tobytes(),
                "Changed pixels, precision or mask")
        for key in KEEP:
            require(header[key] == prior[key] and header.comments[key] == prior.comments[key], f"Changed {key}")
        test.update(status="solved", **inspect(output, solution, original, sources, i, j, track))
        test.update(compare_track(binary, files, baseline, i, output))
        require(test["track_header"] < test["scale_arcsec_per_pixel"], "Asteroid moved by over a pixel")
        accepted.add((i, j))
    verify(files)
    require({(1, 2), (2, 1)} <= accepted, "Lost a reciprocal solution for the middle exposures")
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("directory", type=Path)
    parser.add_argument("scratch", type=Path)
    args = parser.parse_args()
    args.scratch.mkdir(parents=True, exist_ok=True)
    data.conf.allow_internet = False
    with tempfile.TemporaryDirectory(dir=args.scratch) as root:
        output = experiment(args.binary.resolve(), args.directory.resolve(), Path(root))
    print(json.dumps(output, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
