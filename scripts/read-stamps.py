#!/usr/bin/env python3
"""Check an Astrocrab compare directory locally and print a review index.

Only explicitly supplied originals and manifest-listed FITS leaves are read.
Requires Astropy and NumPy. No remote lookups or model calls.
"""
import argparse
import hashlib
import io
import json
import math
from pathlib import Path
import re
import sys
import warnings

from astropy.io import fits
from astropy.wcs import WCS, FITSFixedWarning
import numpy as np


PLANES = ("SCIENCE", "REFERENCE", "DIFFERENCE", "SIGMA", "SIGNIFICANCE", "MODEL", "MASK")
REJECT = 0xBF  # bit 64 is information about interpolation, all others veto the sample
MIB = 1024 * 1024


def check(ok, detail):
    if not ok:
        raise ValueError(detail)


def sha(path):
    digest = hashlib.sha256()
    with path.open("rb") as src:
        for chunk in iter(lambda: src.read(MIB), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read(path, limit):
    check(not path.is_symlink() and path.is_file(), f"expected a regular file for {path.name}")
    with path.open("rb") as src:
        data = src.read(limit + 1)
    check(len(data) <= limit, f"file too large for this reader ({path.name})")
    return data


def unique(pairs):
    result = dict(pairs)
    check(len(pairs) == len(result), "duplicate JSON key")
    return result


def numeric(value):
    check(type(value) in (float, int) and math.isfinite(value), "finite number required")
    return value


def near(x, y, field):
    check(math.isclose(numeric(x), numeric(y), rel_tol=2e-10, abs_tol=1e-10), f"inconsistent {field}")


def image(role, src, manifest, original):
    trace = manifest["provenance"][role]
    for key in ("sha256", "part", "plane", "filter", "name"):
        check(trace[key] == src[key], f"{role} {key} mismatch")
    check(re.fullmatch("[0-9a-f]{64}", src["sha256"]), f"missing {role} digest")
    if original is not None:
        check(sha(original) == src["sha256"], f"{role} input checksum mismatch")
    check(src["date_utc"] == manifest["times"][role + "_utc"], f"{role} time mismatch")
    keys = ("sha256", "part", "plane", "date_utc", "exposure_s", "filter", "unit")
    return dict(original_checked=original is not None, **{k: src[k] for k in keys})


def plane_check(hdu, plane, n, unit, expected):
    h = hdu.header
    check(hdu.name == plane and h["NAXIS"] == 2 and h["NAXIS1"] == h["NAXIS2"] == n,
          f"{plane} extension or dimensions")
    check(h["BITPIX"] == (8 if plane == "MASK" else -32) and h["BUNIT"] == unit,
          f"{plane} storage or unit")
    check(h.get("BSCALE", 1) == 1 and h.get("BZERO", 0) == 0, "unexpected rescaling")
    for key, value in expected.items():
        actual = h.get(key, False if key == "SIMULATD" else None)
        if type(value) in (int, float):
            near(actual, value, key)
        else:
            check(type(actual) is type(value) and actual == value, f"inconsistent {key}")


def stamp(folder, file, c, m, report, units, shared):
    n = m["size_pixels"]
    sign, number = c["sign"], c["id"]
    name = f"residual_{number:04}_{sign[:3]}.fits"
    check(file["file"] == name, "unexpected stamp filename")
    for k in ("flux", "flux_error", "significance", "flags"):
        check(c[k] == file[k], f"{name} {k} mismatch")
    check(numeric(c["flux_error"]) > 0 and all((numeric(c[k]) > 0 if sign == "positive" else
          numeric(c[k]) < 0) for k in ("flux", "significance")), f"{name} sign or uncertainty")
    check(file["centre_in_science_image_fits_pixel"] == [c["x"], c["y"]], f"{name} centre mismatch")
    x0, y0 = file["stamp_first_pixel_in_science_image_fits"]
    check(type(x0) is int and type(y0) is int, "invalid origin")
    x, y = numeric(c["x"]) - x0 + 1, numeric(c["y"]) - y0 + 1
    mid = n // 2 + 1
    check(abs(x - mid) <= .5000001 and abs(y - mid) <= .5000001, f"{name} off centre")
    expected = dict(shared, CANDID=number, CANDSIGN=sign, CANDX=x, CANDY=y, CANDFLUX=c["flux"],
                    CANDERR=c["flux_error"], CANDSIG=c["significance"])
    data = read(folder / name, 4*MIB)
    check(hashlib.sha256(data).hexdigest() == file["sha256"], f"{name} checksum mismatch")
    check(data.startswith(b"SIMPLE  =") and len(data) % 2880 == 0, f"{name} FITS length")
    with fits.open(io.BytesIO(data), memmap=False, do_not_scale_image_data=True) as hdus:
        check(len(hdus) == len(PLANES), f"{name} unexpected HDU count")
        hdus.verify("exception")
        for hdu, plane, unit in zip(hdus, PLANES, units):
            plane_check(hdu, plane, n, unit, expected)
        check(hdus["DIFFERENCE"].header["SIGN"] == "science minus reference", "difference convention")
        mask = hdus["MASK"].data
        usable = mask & REJECT == 0
        count = int(usable.sum())
        check(file["pixels"] == n*n and count == file["valid_pixels"], f"{name} mask count")
        xx, yy = np.arange(n) + x0, np.arange(n)[:, None] + y0
        outside = (xx < 1) | (yy < 1) | (xx > report["science"]["width"]) | (yy > report["science"]["height"])
        check(np.array_equal(mask & 128 != 0, outside), f"{name} outside flag")
        for hdu in hdus[:-1]:
            check(np.isfinite(hdu.data[usable]).all(), f"nonfinite usable pixel in {hdu.name}")
            check(np.isnan(hdu.data[outside]).all(), f"outside padding in {hdu.name}")
        check((hdus["SIGMA"].data[usable] > 0).all(), "nonpositive uncertainty")
        check(0 <= numeric(c["ra"]) < 360 and -90 <= numeric(c["dec"]) <= 90, "sky coordinates")
        # Work in the same reported world frame. This tests the crop shift even at RA zero.
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", FITSFixedWarning)
            w = WCS(hdus[0].header).celestial
            xp, yp = w.all_world2pix([[c["ra"], c["dec"]]], 1, ra_dec_order=True)[0]
            check(math.hypot(xp-x, yp-y) <= .02, f"{name} sky position off by more than 0.02 px")
            for hdu in hdus[1:]:
                check(WCS(hdu.header).celestial.to_header(relax=True) == w.to_header(relax=True),
                      f"{hdu.name} grid mismatch")
    return dict(file=name, sha256=file["sha256"], sign=sign, residual=number, stamp_xy_fits=[x, y],
                science_xy_fits=[c["x"], c["y"]], ra_deg=c["ra"], dec_deg=c["dec"],
                valid_pixels=count, centre_usable=bool(usable[n//2, n//2]),
                **{k: c[k] for k in ("flux", "flux_error", "significance", "flags")})

def index(root, science=None, reference=None):
    folder = root / "stamps"
    check(not folder.is_symlink() and folder.is_dir(), "expected a local stamps directory")
    raw = read(folder / "manifest.json", 32*MIB)
    r = json.loads(read(root / "report.json", 64*MIB), object_pairs_hook=unique)
    m = json.loads(raw, object_pairs_hook=unique)
    for obj, schema in [(r, "astrocrab.compare"), (m, "astrocrab.compare.stamps")]:
        check(obj["schema"] == schema and type(obj["version"]) is int and obj["version"] == 1, schema)
    check(m["tool"] == r["tool"] and r["tool"]["name"] == "astrocrab", "producer mismatch")
    check(m["sign"].startswith("DIFFERENCE is science minus reference") and
          r["sign"].startswith("difference = science - reference"), "difference convention")
    check(m["provenance"]["registration"] == r["registration"], "registration mismatch")
    check(m["provenance"]["program"] == dict(r["tool"], command="compare"), "provenance mismatch")
    residuals = r["residuals"]
    calibrated = residuals["calibrated"]
    simulated = r["simulated_injection"]
    check(type(simulated) is bool and m["simulated_injection"] is simulated, "simulation flag")
    check(type(calibrated) is bool and r["sensitivity"]["calibration_verified"] is calibrated,
          "calibration flag")
    check(m.get("mask_reject_bits", REJECT) == REJECT and
          m.get("identifier", ["sign", "residual"]) == ["sign", "residual"], "unknown mask or identifiers")
    scale = m["scale_and_psf"]
    check(scale["convolved"] == r["psf"]["convolved"] in ("science", "reference"), "PSF convention")
    shared = dict(SIMULATD=simulated, PIXSCALE=m["pixel_scale_arcsec"], CONVOLVD=scale["convolved"],
                  PSFFWHM=scale["matched_fwhm_pixels"], PSFARCS=scale["matched_fwhm_arcsec"],
                  FLUXSCAL=scale["flux_ratio_science_over_reference"], NOISEINF=scale["noise_inflation"],
                  SYSFRAC=scale["systematic_fraction"])
    # The earlier v1 manifests recorded calibration in the report only.
    if "calibration_verified" in m:
        check(m["calibration_verified"] is calibrated, "manifest calibration flag")
        shared["CALVER"] = calibrated
    near(shared["PIXSCALE"], r["science"]["pixel_scale_arcsec"], "pixel scale")
    near(shared["PSFFWHM"], r["psf"]["matched_to_fwhm_pixels"], "FWHM")
    near(shared["PSFARCS"], shared["PSFFWHM"] * shared["PIXSCALE"], "angular width")
    near(shared["FLUXSCAL"], r["photometry"]["flux_ratio_science_over_reference_kernel"], "flux scale")
    near(shared["NOISEINF"], r["noise"]["inflation_applied"], "noise")
    near(shared["SYSFRAC"], r["noise"]["systematic_fraction_of_reference_light"], "systematic noise")
    sci = image("science", r["science"], m, science)
    ref = image("reference", r["reference"]["image"], m, reference)
    check(m["times"]["science_exposure_s"] == sci["exposure_s"], "science exposure")
    check(tuple(e["name"] for e in m["extensions"]) == PLANES, "extension order")
    units = [e["unit"] or "unknown" for e in m["extensions"]]
    su = sci["unit"] or "unknown"
    check(units == [su, ref["unit"] or "unknown", su, su, "sigma", su, "bits"], "plane units")
    n = m["size_pixels"]
    check(type(n) is int and 15 <= n <= 255 and n % 2, "stamp size")
    check(r["stamps"] == dict(folder="stamps", manifest="stamps/manifest.json",
                             size_pixels=n, residuals=len(m["files"])), "stamp manifest mismatch")
    rows = {}
    for sign, collection in [("positive", "candidates"), ("negative", "negative_candidates")]:
        check(residuals["listed_" + sign] == len(residuals[collection]) <= residuals[sign], "listed count")
        for c in residuals[collection]:
            k = (sign, c["id"])
            check(type(c["id"]) is int and c["id"] > 0 and k not in rows and c["sign"] == sign, "residual ID")
            rows[k] = c
    entries = []
    for file in m["files"]:
        key = (file["sign"], file["residual"])
        check(type(key[1]) is int and key in rows, "duplicate or unknown signed residual")
        entries.append(stamp(folder, file, rows.pop(key), m, r, units, shared))
    return dict(schema="astrocrab.stamp_index", version=1, producer=m["tool"],
                manifest_sha256=hashlib.sha256(raw).hexdigest(), simulated_injection=simulated,
                calibration_verified=calibrated, sensitivity_valid=r["sensitivity"]["valid"],
                warning_codes=[w["code"] for w in r["warnings"]], science=sci, reference=ref,
                size_pixels=n, reject_bits=REJECT, scale_and_psf=scale,
                peaks={s: residuals[s] for s in ("positive", "negative")},
                listed_without_stamp=len(rows), entries=entries)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="directory written by astrocrab compare --output")
    parser.add_argument("--science", type=Path, help="also check SHA-256 against the supplied science FITS")
    parser.add_argument("--reference", type=Path, help="also check SHA-256 against the supplied reference FITS")
    args = parser.parse_args()
    try:
        result = index(args.directory, args.science, args.reference)
        print(json.dumps(result, indent=2, allow_nan=False))
    except (ValueError, KeyError, TypeError, IndexError, AttributeError, OSError, ArithmeticError, fits.verify.VerifyError) as err:
        parser.exit(1, f"Stamp check failed: {err}\n")


if __name__ == "__main__":
    main()
