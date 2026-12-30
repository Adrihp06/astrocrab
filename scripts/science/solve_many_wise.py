#!/usr/bin/env python3
"""Blind, leave-one-exposure-out reference sets on four WISE W2 images.

Usage: python3 scripts/science/solve_many_wise.py BINARY IRSA_DIRECTORY SCRATCH
Offline. Requires NumPy, SciPy and Astropy. Input hashes and the observing
metadata allowlist are shared with solve_wise.py. A scientific refusal is
recorded separately from a broken command or a false solution.
"""
import argparse
import hashlib
import itertools
import json
from pathlib import Path
import subprocess
import tempfile

import numpy as np
from astropy.io import fits
from astropy.utils import data
from astropy.wcs import WCS
from scipy.spatial import ConvexHull

from solve_wise import FRAMES, KEEP, angular, require, stats, verify


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read_wcs(header):
    header = header.copy()
    if "RADECSYS" in header:
        header.rename_keyword("RADECSYS", "RADESYS")
    w = WCS(header)
    require(w.has_celestial and w.wcs.radesys == "FK5" and w.wcs.equinox == 2000, "Expected FK5 J2000")
    return w


def scale(w):
    return float(3600 * np.sqrt(abs(np.linalg.det(w.pixel_scale_matrix))))


def blind_copy(path, target):
    values, header = fits.getdata(path, header=True)
    fits.writeto(target, values, fits.Header([header.cards[k] for k in KEEP]))
    copied, clean = fits.getdata(target, header=True)
    basic = {"SIMPLE", "BITPIX", "NAXIS", "NAXIS1", "NAXIS2", "EXTEND"}
    require(set(clean) <= basic.union(KEEP) and not WCS(clean).has_celestial, "Target retains pointing hints")
    require(copied.tobytes() == values.tobytes(), "Samples changed when removing WCS")
    return read_wcs(header)


def grid(w, n, centres=False):
    # FITS pixel centres are one-based. Fractional coverage uses equal-area
    # cells in detector coordinates. The error grid includes all four corners.
    axes = [0.5 + (np.arange(n) + 0.5) * size / n if centres else np.linspace(1, size, n)
            for size in w.pixel_shape]
    return np.array(np.meshgrid(*axes)).reshape(2, -1).T


def overlaps(originals, i, refs):
    # These WCS and overlap estimates are never supplied to the solver.
    old = originals[i]
    sky = old.all_pix2world(grid(old, 101, centres=True), 1)
    masks = []
    for j in refs:
        w = originals[j]
        p = w.all_world2pix(sky, 1)
        require(np.isfinite(p).all(), "Non-finite reference footprint")
        masks.append(np.all((p >= 0.5) & (p < np.array(w.pixel_shape) + 0.5), axis=1))
    return {"by_reference": {FRAMES[j][0]: float(mask.mean()) for j, mask in zip(refs, masks, strict=True)},
            "union": float(np.any(masks, axis=0).mean())}


def invoke(binary, target, refs, output):
    cmd = [binary, "solve", target]
    for path in refs:
        cmd.extend(["--reference", path])
    cmd.extend(["--output", output, "--json", "--offline", "--threads", "1"])
    p = subprocess.run(cmd, capture_output=True, text=True, timeout=300)
    if p.returncode:
        require(p.returncode == 1 and not output.exists(), f"Unexpected failure: {p.stderr}")
        why = p.stderr.strip().removeprefix("error: ")
        require(why, "Empty failure message")
        return None, why.replace(str(target.parent), "SCRATCH").replace(str(refs[0].parent), "INPUT")
    require(output.is_file(), "No output FITS")
    return json.loads(p.stdout), None


def mean_sky(points):
    ra, dec = np.deg2rad(points).T
    x, y, z = np.mean([np.cos(ra) * np.cos(dec), np.sin(ra) * np.cos(dec), np.sin(dec)], axis=1)
    return np.rad2deg([np.arctan2(y, x), np.arctan2(z, np.hypot(x, y))])


def coordinates(matches, references):
    """Reconstruct every reference directly from its contributing pixels."""
    used, means, diameters = set(), [], []
    counts = np.zeros((len(references), 2), dtype=int)
    limit = min(3., *(scale(w) for w in references))
    for m in matches:
        require(m["reference_xy"] is None and m["reference_members"], "Missing member provenance")
        require(m["role"] in ("fit", "held_out"), "Unknown role")
        frames, points = set(), []
        for member in m["reference_members"]:
            k = member["frame"] - 1
            require(0 <= k < len(references) and k not in frames, "Invalid or repeated member frame")
            frames.add(k)
            w = references[k]
            xy = np.array([member["x"], member["y"]])
            require(((xy >= 0.5) & (xy < np.array(w.pixel_shape) + 0.5)).all(), "Member outside image")
            key = (k, *xy)
            require(key not in used, "Reference detection reused")
            used.add(key)
            counts[k, int(m["role"] == "held_out")] += 1
            point = w.all_pix2world([xy], 1)[0]
            require(angular(point, np.array([member["ra"], member["dec"]])) < 1e-5, "Incorrect member WCS")
            points.append(point)
        diameter = max((angular(a, b) for a, b in itertools.combinations(points, 2)), default=0.)
        require(diameter <= limit + 1e-5, "Reference group exceeds the pairwise angular limit")
        diameters.append(float(diameter))
        mean = mean_sky(np.array(points))
        require(angular(mean, np.array([m["ra"], m["dec"]])) < 1e-5, "Incorrect group direction")
        means.append(mean)
    require(np.all(counts[:, 0] >= 3), "Reference contributes fewer than three fit stars")
    return np.array(means), counts, max(diameters)


def audit(target, output, report, paths, old, references):
    require(report["status"] == "solved" and report["reference"]["kind"] == "fits_set", "Wrong solve type")
    require(not report["input"]["had_readable_wcs"] and report["input"]["sha256"] == digest(target),
            "Wrong blind exposure")
    require(report["output"]["sha256"] == digest(output), "Wrong output digest")
    ref = report["reference"]
    for row, path in zip(ref["frames"], paths, strict=True):
        require(Path(row["file"]).resolve() == path and row["sha256"] == digest(path)
                and (row["part"], row["plane"]) == (0, 1), "Incorrect reference identity or selection")
    with fits.open(output, checksum=True) as hdus:
        hdus.verify("exception")
        require(len(hdus) == 1, "Expected one primary image")
        values, header = hdus[0].data, hdus[0].header
        raw, prior = fits.getdata(target, header=True)
        require(values.shape == raw.shape and values.dtype == raw.dtype and values.tobytes() == raw.tobytes(),
                "Changed pixels, precision or mask")
        for key in KEEP:
            require(header[key] == prior[key] and header.comments[key] == prior.comments[key], f"Changed {key}")
        new = read_wcs(header)
    matches, q = report["matches"], report["quality"]
    require(q["absolute_error_arcsec"] is None, "Claimed absolute accuracy")
    xy = np.array([[m["x"], m["y"]] for m in matches])
    require(len(np.unique(xy, axis=0)) == len(xy) == q["inliers"], "Repeated target or wrong match count")
    require(((xy >= 0.5) & (xy < np.array(old.pixel_shape) + 0.5)).all(), "Target outside image")
    held = np.array([m["role"] == "held_out" for m in matches])
    positions, counts, diameter = coordinates(matches, references)
    residual = angular(new.all_pix2world(xy, 1), positions)
    np.testing.assert_allclose(residual, [m["residual_arcsec"] for m in matches], atol=1e-5, rtol=0)
    require(q["held_out"] == held.sum() and q["fit_stars"] == (~held).sum(), "Incorrect match counts")
    fit, check = stats(residual[~held]), stats(residual[held])
    for subset, key in [(check, "held_out_rms_arcsec"), (fit, "fit_rms_arcsec")]:
        require(abs(subset["rms"] - q[key]) < 1e-5, f"Reported {key} disagrees with WCS")
    require(header["ACNVAL"] == check["n"] and abs(header["ACVRMS"] - check["rms"]) < 1e-5,
            "FITS validation cards disagree with the measured residuals")
    pixel = scale(new)
    require(abs(pixel - report["wcs"]["arcsec_per_pixel"]) < 1e-5, "Incorrect angular scale")
    require(fit["rms"] <= 0.5 * pixel and check["rms"] <= 0.65 * pixel and check["max"] <= 1.5 * pixel,
            "Accepted a plate outside the residual limits")
    hull = ConvexHull(xy[~held])
    coverage = hull.volume / np.prod(old.pixel_shape)
    require(abs(coverage - q["coverage_fraction"]) < 1e-8, "Incorrect training footprint area")
    require(check["n"] >= 3 and fit["n"] >= (24 if new.sip else 9)
            and coverage >= (0.32 if new.sip else 0.18), "Insufficient support for plate model")
    mesh = grid(old, 41)
    inside = np.all(mesh @ hull.equations[:, :2].T + hull.equations[:, 2] <= 1e-8, axis=-1)
    delta = angular(new.all_pix2world(mesh, 1), old.all_pix2world(mesh, 1))
    truth = angular(old.all_pix2world(xy, 1), positions)
    return {"projection": report["wcs"]["projection"], "native_arcsec_per_pixel": scale(old),
            "solved_arcsec_per_pixel": pixel, "training_coverage": float(coverage), "fit": fit, "held_out": check,
            "member_counts": [{"frame": k, "fit": int(a), "held_out": int(b)}
                              for k, (a, b) in enumerate(counts, 1)],
            "largest_group_diameter": diameter, "associations_vs_original": stats(truth),
            "grid_header": stats(delta), "inside_hull_header": stats(delta[inside]),
            "outside_hull_header": stats(delta[~inside]) if (~inside).any() else None}


def agrees_with_hidden_wcs(result):
    # Use the withheld plate scale, independent of any error in the fitted scale.
    return all(result[key]["rms"] < result["native_arcsec_per_pixel"]
               for key in ("inside_hull_header", "associations_vs_original"))


def negatives(binary, target, refs, old, work):
    # Reuse a successful design if available. Only alter private copies
    # of references. The hidden plate is never passed to the command.
    duplicate = work / "different-name.fits"
    duplicate.write_bytes(refs[0].read_bytes())
    wrong_epoch = work / "epoch.fits"
    with fits.open(refs[2]) as hdus:
        hdus[0].header["EQUINOX"] = 1950.0
        hdus.writeto(wrong_epoch)
    shifted = []
    for i, path in enumerate(refs):
        shifted.append(work / f"rival-{i}.fits")
        with fits.open(path) as hdus:
            hdus[0].header["CRVAL1"] += 3.0
            hdus.writeto(shifted[-1])
    errors = {}
    for case, path, words in [
        ("duplicate_bytes", duplicate, ("repeated", "distinct", "duplicate")),
        ("incompatible_equinox", wrong_epoch, ("1950", "equinox", "frame")),
        ("shifted_ra_3_deg", shifted[2], ("overlap", "connect", "common positions")),
    ]:
        report, why = invoke(binary, target, [*refs[:2], path], work / f"{case}.fits")
        require(report is None, f"Accepted invalid reference set: {case}")
        require(any(token in why.lower() for token in words), f"Unexpected rejection of {case}: {why}")
        errors[case] = why

    # A common rotation preserves relative geometry and can pass internal
    # checks. Verify that the independent comparison detects any such plate.
    output = work / "common.fits"
    report, why = invoke(binary, target, shifted, output)
    if report is None:
        return errors, {"status": "solver_refused", "reason": why}
    result = audit(target, output, report, shifted, old, [read_wcs(fits.getheader(p)) for p in shifted])
    require(not agrees_with_hidden_wcs(result), "Failed to catch a common reference offset")
    return errors, {"status": "caught_by_hidden_wcs", "held_out_rms": result["held_out"]["rms"],
                    "inside_hull_rms": result["inside_hull_header"]["rms"]}


def experiment(binary, directory, work):
    files = [directory / (f[0] + "-w2-int-1b.fits") for f in FRAMES]
    verify(files)
    targets = [work / f"target-{i}.fits" for i in range(len(files))]
    originals = [blind_copy(path, target) for path, target in zip(files, targets, strict=True)]
    hashes = [digest(target) for target in targets]
    trials, accepted = [], []
    for i, target in enumerate(targets):
        refs = [j for j in range(len(files)) if i != j]
        paths = [files[j] for j in refs]
        trial = {"target": FRAMES[i][0], "references": [FRAMES[j][0] for j in refs],
                 "overlap_fraction": overlaps(originals, i, refs)}
        trials.append(trial)
        output = work / f"solved-{i}.fits"
        report, why = invoke(binary, target, paths, output)
        if report is None:
            require(why.startswith(("Ambiguous", "Insufficient field coverage", "Not enough held-out",
                                    "Held-out", "Too few independent stars", "No reliable common star pattern",
                                    "Too many similar triangles", "Reference", "Not enough reference")), why)
            trial.update(status="refused", reason=why)
            continue
        result = audit(target, output, report, paths, originals[i], [originals[j] for j in refs])
        require(agrees_with_hidden_wcs(result), f"False plate or wrong associations for {trial['target']}")
        repeated = work / f"repeat-{i}.fits"
        again, why = invoke(binary, target, paths, repeated)
        require(again and report["matches"] == again["matches"] and report["quality"] == again["quality"]
                and digest(output) == digest(repeated), f"Non-reproducible solve: {why}")
        trial.update(status="solved", repeat_identical=True, **result)
        accepted.append(i)

    control = accepted[0] if accepted else 0
    others = [p for j, p in enumerate(files) if j != control]
    refusals, common = negatives(binary, targets[control], others, originals[control], work)
    verify(files)
    require([digest(t) for t in targets] == hashes, "Blind inputs changed")
    return {"units": "radial arcsec except fractions, counts and labelled fields",
            "method": "101x101 detector-cell overlap, 41x41 WCS comparison including corners",
            "solved": len(accepted), "refused": len(trials) - len(accepted), "trials": trials,
            "negative_target": FRAMES[control][0], "negative_refusals": refusals,
            "all_references_ra_plus_3_deg": common}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("directory", type=Path)
    parser.add_argument("scratch", type=Path)
    args = parser.parse_args()
    args.scratch.mkdir(parents=True, exist_ok=True)
    data.conf.allow_internet = False
    with tempfile.TemporaryDirectory(dir=args.scratch.resolve()) as root:
        output = experiment(args.binary.resolve(), args.directory.resolve(), Path(root))
    print(json.dumps(output, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
