"""Independent offline controls for deep --add, --streams and --depth-map.

No archive images are used. Target position, strength and angle come from
the generator. Record positive and negative responses also on empty fields.
Use a scratch directory with room for four 384 x 384 float images and maps.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess as sp
from tempfile import TemporaryDirectory

from astropy.io import fits
from astropy.wcs import WCS
import numpy as np
from scipy import ndimage

from fields import header


N = 384
OFFSETS = [(0., 0.), (3.4, -2.), (-6., 4.5), (-1.25, -5.3)]
SCALE = .7
ZERO = 25.
BINS = (.2, .4, .65)
Y, X = np.indices((N, N))
SEED = 801384


def targets(index):
    rows = []
    for row in range(3):
        for col in range(3):
            offset = 3*row+col+index
            rows.append(dict(x=63+128*row, y=63+128*col, peak=BINS[offset%3],
                             sigma=[5., 8., 10.][(row+index//3)%3]))
    return rows


def cube(index):
    rng = np.random.default_rng(SEED+index)
    noise = []
    for dx, dy in OFFSETS:
        n = rng.normal(0., 1., size=(N, N))
        if index % 2:
            for axis in (0, 1):
                kernel = np.array([.18, 1., .18])
                n = ndimage.convolve1d(n, kernel / np.linalg.norm(kernel), axis=axis, mode="wrap")
        noise.append(n + 50 + .15 * (X-Y) / N)
    return noise


def prepare(folder, noise, index, mode):
    centres = targets(index)
    inputs = []
    for k, (dx, dy) in enumerate(OFFSETS):
        field = noise[k].copy()
        if mode == "patch":
            for t in centres:
                rr = (X-t["x"]-dx)**2 + (Y-t["y"]-dy)**2
                field += t["peak"] * np.exp(-rr/(2*t["sigma"]**2))
        if mode == "ridge":
            for j, t in enumerate(centres):
                t["theta"] = (index*17+j*20) % 180
                theta = np.deg2rad(t["theta"])
                a, b = X-t["x"]-dx, Y-t["y"]-dy
                u = a*np.cos(theta) + b*np.sin(theta)
                v = -a*np.sin(theta) + b*np.cos(theta)
                field += t["peak"] * np.exp(-.5*((u/24)**2+(v/2.5)**2))
        if mode == "single-hit" and k == 0:
            field += 4.*np.exp(-.5*((X-140.)**2 + (Y-155.)**2)/8.**2)
        hdr = header(N, SCALE, k=k, dx=dx, dy=dy, name="Synthetic")
        hdr["OBJECT"] = "Artificial field for regression controls"
        hdr["MAGZP"] = ZERO
        name = f"e{k}.fits"
        fits.writeto(folder / name, field.astype("f4"), hdr)
        inputs.append(name)
    return centres, inputs


def run(cli, folder, inputs, joint, mode):
    def hashes():
        return [hashlib.sha256((folder / f).read_bytes()).digest() for f in inputs]
    before = hashes()
    opts = ["deep", inputs[0], "--threads", "1", "--multiscale-sky", "--mesh-size", "80",
            "--scales", "9,17,33", "--map", "mask.fits", "--json"]
    if joint:
        opts += [part for f in inputs[1:] for part in ("--add", f)]
        opts += ["--coadd", "sum.fits"]
    if mode in ("ridge", "null"):
        opts += ["--streams", "--stream-map", "stream.fits"]
    if mode == "null":
        opts += ["--depth-map", "depth.fits", "--aperture-px", "8", "--sky-map", "sky.fits"]
    job = sp.run([cli, *opts], cwd=folder, capture_output=True)
    if job.returncode:
        raise RuntimeError(job.stderr.decode())
    assert before == hashes()
    doc = json.loads(job.stdout)
    if joint:
        assert doc["joint"]["used"] == 4 and doc["joint"]["excluded"] == 0
        assert doc["image"]["sha256"] == hashlib.sha256((folder / "sum.fits").read_bytes()).hexdigest()
    valid = fits.getdata(folder / "mask.fits") != 255
    assert valid.sum() == doc["coverage"]["tested_centres"]
    if mode in ("ridge", "null"):
        ridge = fits.getdata(folder / "stream.fits")
        doc["tested_ridge"] = int(np.isfinite(ridge).sum())
        assert not doc["streams"]["truncated"]
    if mode == "null":
        depth, support = (fits.getdata(folder / "depth.fits", i) for i in range(2))
        plane = fits.getdata(folder / ("sum.fits" if joint else inputs[0]))
        sky = fits.getdata(folder / "sky.fits")
        # Independent aperture means. In a null field, membership is known
        # from finite depth centres. The block size is 96 by 96 in this test.
        residual = np.where(np.isfinite(depth), plane.astype(float)-sky, np.nan)
        delta = []
        wcs = WCS(fits.getheader(folder / "depth.fits"))
        origin = WCS(fits.getheader(folder / inputs[0]))
        for y in range(0, N, 96):
            for x in range(0, N, 96):
                cell = np.s_[y:y+96, x:x+96]
                boxes = residual[cell].reshape(12, 8, 12, 8).mean(axis=(1, 3))
                count = int(np.isfinite(boxes).sum())
                assert np.all(support[cell] == count) and count >= 24
                rms = 1.4826022185 * np.nanmedian(np.abs(boxes - np.nanmedian(boxes)))
                ref = ZERO-2.5*np.log10(3*rms/SCALE**2)
                delta.append(abs(np.nanmedian(depth[cell])-ref))
        assert max(delta) < .001, max(delta)
        xy = np.array([[.5, 1.], [N, N], [N/2, N/2]])
        np.testing.assert_allclose(wcs.all_world2pix(origin.all_pix2world(xy, 1), 1), xy, atol=1e-5)
        doc["depth_error"] = float(max(delta))
    for f in ("mask.fits", "sum.fits", "stream.fits", "depth.fits", "sky.fits"):
        (folder/f).unlink(missing_ok=True)
    return doc


def assess(doc, t, mode):
    if mode == "patch":
        for row in doc["regions"]:
            if row["sign"] != "positive":
                continue
            x, y = row["peak_xy"]
            if np.hypot(x-1-t["x"], y-1-t["y"]) <= 2*t["sigma"] and any(
                y == t["y"]+1 and a <= t["x"]+1 <= b for y, a, b in row["runs"]
            ):
                return row["id"]
    else:
        for seg in doc["streams"]["segments"]:
            if seg["sign"] != "positive":
                continue
            diff = abs((seg["angle_ccw_from_x_deg"] - t["theta"] + 90) % 180 - 90)
            if np.hypot(seg["x"]-1-t["x"], seg["y"]-1-t["y"]) <= 21 and diff <= 15:
                return seg["id"]
    return None


def score(rows, rounds, validate):
    stats = {}
    for joint in (False, True):
        group = [r for r in rows if r["joint"] == joint]
        null = [r for r in group if r["mode"] == "null"]
        result = stats["joint" if joint else "single"] = {
            k: sum(r.get(k, 0) for r in null)
            for k in ("tested", "positive", "negative", "tested_ridge", "ridge", "negative_ridge", "in_both")
        }
        result["false_per_mpx"] = 1e6*result["positive"]/result["tested"]
        result["false_ridges_per_mpx"] = 1e6*result["ridge"]/result["tested_ridge"]
        result["depth"] = float(np.median([r["depth"] for r in null]))
        result["max_depth_error"] = float(max(r["depth_error"] for r in null))
        for mode in ("patch", "ridge"):
            cases = [r for r in group if r["mode"] == mode]
            result[mode+"_recovery"] = [sum(r["recovered"][k] for r in cases) for k in range(3)]
            if joint and mode == "patch":
                result["patch_repeated"] = sum(r["in_both"] for r in cases)
                result["patch_same_sign"] = sum(r["same_sign"] for r in cases)
        if joint:
            hit = [r for r in group if r["mode"] == "single-hit"]
            result["one_frame"] = {k: sum(r[k] for r in hit) for k in ("detected", "in_both", "same_sign")}
    if validate:
        # Exploratory runs used indices 0 to 23. These bounds precede the
        # validation run and express regression limits for this simulator.
        s, j = stats["single"], stats["joint"]
        assert j["false_per_mpx"] <= 8 and j["false_ridges_per_mpx"] <= 3, j
        assert j["one_frame"]["detected"] >= .50 * rounds and j["one_frame"]["in_both"] <= .1 * rounds, j
        assert j["in_both"] <= 3 and j["patch_repeated"] >= .35 * 9 * rounds, j
        for key, ratios in (("patch_recovery", [.20, .65, .85]), ("ridge_recovery", [0., .35, .75])):
            assert sum(j[key]) > sum(s[key]), (key, stats)
            assert all(v >= ratio*3*rounds for v, ratio in zip(j[key], ratios)), (key, j)
        assert j["depth"] - s["depth"] > 0.40, stats
    return stats


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--scratch", type=Path, required=True)
    parser.add_argument("--rounds", default=24, type=int)
    parser.add_argument("--start", default=0, type=int)
    parser.add_argument("--validate", action="store_true", help="check the 24 held-out fields starting at 24")
    args = parser.parse_args()
    if args.validate and (args.start != 24 or args.rounds != 24 or not __debug__):
        parser.error("validation uses --start 24 --rounds 24 and Python assertions")
    cli = args.binary.resolve(strict=True)
    if not 1 <= args.rounds <= 256:
        parser.error("use 1 to 256 rounds")
    rows = []
    for i in range(args.start, args.start+args.rounds):
        noise = cube(i)
        for mode in ("null", "patch", "ridge", "single-hit"):
            with TemporaryDirectory(dir=args.scratch.resolve()) as work:
                tmp = Path(work)
                centres, inputs = prepare(tmp, noise, i, mode)
                for joint in ([True] if mode == "single-hit" else [False, True]):
                    doc = run(cli, tmp, inputs, joint, mode)
                    data = dict(index=i, correlated=bool(i%2), mode=mode, joint=joint)
                    if mode == "null":
                        if joint:
                            data["in_both"] = sum(r["split_test"]=="detected_in_both" for r in doc["joint"]["regions"])
                        data.update(positive=doc["counts"]["positive"], negative=doc["counts"]["negative"],
                                    tested=doc["coverage"]["tested_centres"], ridge=doc["streams"]["positive"],
                                    negative_ridge=doc["streams"]["negative"], tested_ridge=doc["tested_ridge"],
                                    depth_error=doc["depth_error"], depth=doc["depth"]["median_mag_arcsec2"])
                    elif mode == "single-hit":
                        ident = assess(doc, dict(x=140, y=155, sigma=8), "patch")
                        data.update(detected=ident is not None, same_sign=any(
                            r["same_sign"] is True and r["region_id"] == ident for r in doc["joint"]["regions"]),
                            in_both=any(r["split_test"]=="detected_in_both" and r["region_id"] == ident for r in doc["joint"]["regions"]))
                    else:
                        ids = [assess(doc, t, mode) for t in centres]
                        assert len({k for k in ids if k}) == sum(bool(k) for k in ids)
                        data["recovered"] = [sum(bool(k) for k, t in zip(ids, centres) if t["peak"] == v)
                                             for v in BINS]
                        if joint and mode == "patch":
                            data["same_sign"] = sum(r["same_sign"] is True and r["region_id"] in ids
                                                    for r in doc["joint"]["regions"])
                            data["in_both"] = sum(r["split_test"]=="detected_in_both" and r["region_id"] in ids
                                                   for r in doc["joint"]["regions"])
                    rows.append(data)
    print(json.dumps(dict(seed=SEED, side=N, peaks=BINS, offsets=OFFSETS,
                          start=args.start, rounds=args.rounds, validation=args.validate,
                          summary=score(rows, args.rounds, args.validate), results=rows), indent=1))


if __name__ == "__main__":
    main()
