"""Independent spherical projection, aperture and spatial PSF checks."""

import warnings
from pathlib import Path
from tempfile import TemporaryDirectory

import astropy.units as u
import numpy as np
from astropy.coordinates import SkyCoord
from astropy.io import fits
from astropy.time import Time
from astropy.wcs import WCS, FITSFixedWarning
from diffuse import store
from fields import SCALE, command, field, header, location_scale, parser
from photutils.aperture import CircularAperture
from repeats import star

warnings.filterwarnings("ignore", category=FITSFixedWarning, message=".*datfix.*")
R = 4.5


def cut(data, n, x, y):
    p = data[y : y + n, x : x + n]
    m, s = location_scale(p)
    return 100.0 + (p - m) / s


def lightcurve(args, tmp, survey, k, img, rng, mode):
    n = 160
    scale = SCALE[survey]
    centre = n / 2 + 0.31, n / 2 - 0.23
    comparisons = [(32.0, 30.0), (126.0, 35.0), (39.0, 123.0), (123.0, 120.0)]
    coords = WCS(header(n, scale)).all_pix2world([centre] + comparisons + [(2.0, 85.0), (7.0, 76.0)], 0)
    stars = tmp / "stars.csv"
    stars.write_text("ra,dec,name\n" + "".join(f"{r},{d},ref{i}\n" for i, (r, d) in enumerate(coords[1:5])))
    files = []
    measurements = []
    for j, c in enumerate(rng.permutation(25)[:10]):
        npix = 176
        sample = cut(img, n, (c % 5) * npix, (c // 5) * npix)
        a = rng.normal(100.0, 1.0, (n, n)) if mode == "gaussian" else sample.copy()
        dx, dy = rng.uniform(-0.45, 0.45, 2)
        transparency = rng.uniform(0.72, 1.15)
        depth = 0.75 if j in (3, 4) else 1.0
        hdr = header(n, scale, j, dx, dy, survey)
        sigma = rng.uniform(1.15, 1.48)
        x, y = centre[0] + dx, centre[1] + dy
        signal = star(a, x, y, 1350.0 * transparency * depth, sigma)
        for i, (rx, ry) in enumerate(comparisons):
            factor = 1.65 if i == 3 and j % 2 == 1 else 1.0
            star(a, rx + dx, ry + dy, (1700 + 190 * i) * transparency * factor, sigma)
        # Compare with an independent 8 x 8 mask and, separately, the exact
        # circle. The latter defines the reference flux for bias and coverage.
        ap = CircularAperture([x, y], R)
        c8 = ap.to_mask(method="subpixel", subpixels=8)
        exact = ap.to_mask(method="exact")
        truth = float(exact.multiply(signal).sum())
        a = a.astype("f4")
        weighted = float(c8.multiply(a.astype(float)).sum())
        measurements.append((truth, depth, weighted, float(c8.data.sum())))
        files.append(f"e{j}.fits")
        fits.writeto(tmp / files[-1], a, hdr, overwrite=True)
    doc = command(
        args.binary, tmp, "photometry", *files, "--sky", *coords[0], "--radius", R, "--references", stars
    )
    check = doc["groups"][0]["comparison_screen"][3]
    if mode == "gaussian":
        assert check["reason"] is not None, (survey, k, mode, doc["groups"])
    points = []
    for j, p in enumerate(doc["points"]):
        truth, depth, weighted, area = measurements[j]
        m = p["target"]["aperture"]
        flux = m["flux"]
        error = m["flux_error"]
        usable = flux is not None and error is not None and error > 0.0
        dif = None
        if usable and np.isfinite(weighted):
            dif = abs(flux - (weighted - m["sky"] * area))
            assert dif < 1.0e-4, (survey, k, j, dif)
        relative = p["relative_flux"]
        points.append(
            {
                "survey": survey,
                "kind": mode,
                "layout": k,
                "index": j,
                "truth": truth,
                "flux": flux,
                "err": error,
                "error_in_sigma": (flux - truth) / error if usable else None,
                "photutils8_abs_difference": dif,
                "target_ratio": depth,
                "ratio": relative,
                "ratio_err": p["relative_flux_error"],
                "excluded": check["reason"],
                "flags": "|".join(p["target"]["flags"] + m["flags"] + p["warnings"]),
            }
        )
    for i, reason in [(-2, "aperture_clipped"), (-1, "sky_clipped")]:
        edge = command(args.binary, tmp, "photometry", files[0], "--sky", *coords[i], "--radius", R)
        assert reason in edge["points"][0]["target"]["aperture"]["flags"]
        if i == -2:
            assert edge["points"][0]["target"]["aperture"]["flux"] is None
    return points


def plant(a, coords, fluxes, width, gradient=0.0):
    for (x, y), f in zip(coords, fluxes):
        x0, y0 = max(0, int(x) - 12), max(0, int(y) - 12)
        star(a[y0 : y0 + 25, x0 : x0 + 25], x - x0, y - y0, f, width * (1.0 + gradient * (x / len(a) - 0.5)))


def astrometry(args, tmp, survey, k, image, rng):
    n = 368
    scale = SCALE[survey]
    x, y = rng.integers(0, image.shape[0] - n, 2)
    a = cut(image, n, x, y)
    hdr = header(n, scale, k, name=survey)
    wcs = WCS(hdr)
    # Catalogue positions at J2016.0 with random motions up to 450 mas/yr.
    orig = rng.uniform(26.0, n - 26.0, (135, 2))
    sky = wcs.all_pix2world(orig, 0)
    pm = rng.uniform(-450.0, 450.0, (len(orig), 2))
    ref = SkyCoord(
        ra=sky[:, 0] * u.deg,
        dec=sky[:, 1] * u.deg,
        distance=1.0 * u.kpc,
        pm_ra_cosdec=pm[:, 0] * u.mas / u.yr,
        pm_dec=pm[:, 1] * u.mas / u.yr,
        radial_velocity=0.0 * u.km / u.s,
        obstime=Time(2016.0, format="jyear"),
    )
    now = ref.apply_space_motion(new_obstime=Time(hdr["DATE-OBS"]) + 15.0 * u.s)
    xy = wcs.all_world2pix(np.column_stack((now.ra.deg, now.dec.deg)), 0)
    plant(a, xy, rng.uniform(1400.0, 7000.0, len(orig)), 1.28)
    shift = rng.uniform(-3.0, 3.0, 2)
    hdr["CRPIX1"] += shift[0]
    hdr["CRPIX2"] += shift[1]
    fits.writeto(tmp / "epoch.fits", a.astype("f4"), hdr, overwrite=True)
    path = tmp / "refs.csv"
    path.write_text(
        "ra,dec,name,ref_epoch,pmra,pmdec\n"
        + "".join(
            f"{r},{d},r{i},2016,{east},{north}\n" for i, ((r, d), (east, north)) in enumerate(zip(sky, pm))
        )
    )
    doc = command(args.binary, tmp, "doctor", "epoch.fits", "--catalogue", path, accept=(0, 2, 3, 4))
    c = next(v for v in doc["checks"] if v["id"] == "astrometry")
    m = c.get("measurements") or {}
    model = m.get("model") or {}
    cv = m.get("cross_validation") or {}
    estimate = model.get("shift_of_centre_pixels")
    delta = estimate - shift if estimate is not None else (None, None)
    return {
        "survey": survey,
        "layout": k,
        "status": c["status"],
        "pairs": m.get("associations"),
        "dx": shift[0],
        "dy": shift[1],
        "error_x": delta[0],
        "error_y": delta[1],
        "offset": float(np.linalg.norm(delta)) if estimate else None,
        "cross_rms": cv.get("rms_pixels"),
        "cross_p95": cv.get("p95_pixels"),
    }


def subtraction(args, tmp, survey, k, image, rng):
    # Different sky cutouts drive the two noise fields. Replace unrelated
    # bright cores and holes in this specific PSF experiment only.
    n = 368
    scale = SCALE[survey]
    science, reference = cut(image, n, 0, 0), cut(image, n, 480, 480)
    for a in (science, reference):
        bad = ~np.isfinite(a) | (abs(a - 100.0) > 3.5)
        a[bad] = rng.normal(100.0, 1.0, bad.sum())
    points = np.array([(x, y) for x in range(31, 338, 30) for y in range(31, 338, 30)], float)
    points += rng.uniform(-2.0, 2.0, points.shape)
    flux = rng.uniform(2000.0, 7800.0, len(points))
    gradient = [0.0, 0.20, 0.36, 0.48][k % 4]
    dx, dy = rng.uniform(-0.45, 0.45, 2)
    plant(reference, points, flux, 1.08)
    plant(science, points + [dx, dy], flux * 1.14, 1.5, gradient)
    ref_h = header(n, scale, 0, name=survey)
    sci_h = header(n, scale, 1, dx, dy, survey)
    fits.writeto(tmp / "ref.fits", reference.astype("f4"), ref_h, overwrite=True)
    x, y = 106.0 + dx, 166.0 + dy
    rows = []
    for amount in (0.0, 600.0):
        a = science.copy()
        star(a, x, y, amount, 1.5 * (1.0 + gradient * (x / n - 0.5)))
        fits.writeto(tmp / "sci.fits", a.astype("f4"), sci_h, overwrite=True)
        for option in ([], ["--spatial-psf"]):
            d = command(args.binary, tmp, "compare", "sci.fits", "ref.fits", *option, accept=(0, 2, 4))
            r = d.get("residuals") or {}
            psf = (d.get("psf") or {}).get("spatial") or {}
            near = [v for v in r.get("candidates", []) if np.hypot(v["x"] - x - 1, v["y"] - y - 1) < 2.0]
            match = near[0] if amount and len(near) == 1 else {}
            rows.append(
                {
                    "survey": survey,
                    "layout": k,
                    "width_gradient": gradient,
                    "truth": amount,
                    "requested": "trial" if option else "global",
                    "status": d.get("status"),
                    "rejected": (d.get("rejected") or {}).get("code"),
                    "cause": (d.get("rejected") or {}).get("cause"),
                    "warnings": "|".join(w["code"] for w in d.get("warnings", [])),
                    "selected": psf.get("selected"),
                    "reason": psf.get("reason"),
                    "global_median": psf.get("global_median"),
                    "local_median": psf.get("local_median"),
                    "global_p90": psf.get("global_p90"),
                    "local_p90": psf.get("local_p90"),
                    "positive": r.get("positive"),
                    "negative": r.get("negative"),
                    "calibrated": r.get("calibrated"),
                    "noise": (d.get("noise") or {}).get("significance_scatter"),
                    "sensitivity": (d.get("sensitivity") or {}).get("valid"),
                    "recovered": int(bool(match)),
                    "measured": match.get("flux"),
                    "err": match.get("flux_error"),
                    "flags": "|".join(match.get("flags", [])),
                }
            )
    return rows


if __name__ == "__main__":
    p = parser(__doc__)
    p.add_argument("--binary", required=True, type=Path)
    p.add_argument("--out", required=True, type=Path)
    p.add_argument("--layouts", type=int, default=8)
    a = p.parse_args()
    a.binary = a.binary.resolve(strict=True)
    a.out.mkdir(exist_ok=True, parents=True)
    for survey in a.survey:
        image, rng, _ = field(a.root, a.dataset, survey, "lightcurve")
        _, rng_ast, _ = field(a.root, a.dataset, survey, "astrometry")
        _, rng_diff, _ = field(a.root, a.dataset, survey, "psf")
        phot, ast, diff = [], [], []
        for k in range(a.layouts):
            with TemporaryDirectory(dir=a.root) as d:
                tmp = Path(d)
                for mode in ["gaussian", "archive"]:
                    phot.extend(lightcurve(a, tmp, survey, k, image, rng, mode))
                ast.append(astrometry(a, tmp, survey, k, image, rng_ast))
                diff.extend(subtraction(a, tmp, survey, k, image, rng_diff))
        store(a.out / f"lightcurve-{survey}.csv", phot)
        store(a.out / f"astrometry-{survey}.csv", ast)
        store(a.out / f"psf-{survey}.csv", diff)
        print(survey, len(phot), "points", len(ast), "fits", len(diff), "pairs", flush=True)
