"""Surface-brightness injections and a two-method survey of null fields.
See docs/science-controls.md for selection rules. Archive pixels stay local.
"""

import csv
import json
import os
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

import numpy as np
from astropy.io import fits
from fields import SCALE, SIZE, field, header, location_scale, parser
from scipy import ndimage

WIDTHS = {
    "galaxy": [4.0, 8.0, 13.0],  # exponential scale length
    "halo": [8.0, 14.0, 22.0],  # radius of the peak
    "stream": [1.5, 3.0, 5.0],  # transverse standard deviation
}
PEAKS = [0.20, 0.45, 0.85]
PILOT = {
    "astrocrab": [3.5, 3.625, 3.75, 3.875, 4.0, 4.5],
    "noisechisel": [0.99],
}
DEFAULT = {"astrocrab": 3.875, "noisechisel": 0.99}
MINAREA = 12


def nc_command(a, image, out, q):
    cfg = []
    if a.nc_config:
        cfg = [f"--config={a.nc_config / (key + '.conf')}" for key in ("astnoisechisel", "gnuastro")]
    return [
        a.noisechisel,
        *cfg,
        "--numthreads=1",
        "--hdu=0",
        "--rawoutput",
        "--quiet",
        f"--snquant={q}",
        f"--output={out}",
        str(image),
    ]


def ac_command(a, image, out, threshold):
    return [
        str(a.binary),
        "deep",
        str(image),
        "--threads",
        "1",
        "--map",
        str(out),
        "--threshold",
        str(threshold),
    ]


def expand_background(doc):
    b = doc["background"]
    shape = b["rows"], b["columns"]
    values = np.asarray([n["sky"] for n in b["nodes"]], dtype=float).reshape(shape)
    coord = [(np.arange(SIZE) + 0.5) * n / SIZE - 0.5 for n in shape]
    return ndimage.map_coordinates(values, np.meshgrid(*coord, indexing="ij"), order=1, mode="nearest")


def measure(a, image, method, param):
    out = image.with_name("detections.fits")
    cmd = (
        ac_command(a, image, out, param) + ["--json"]
        if method == "astrocrab"
        else nc_command(a, image, out, param)
    )
    run = subprocess.run(cmd, check=False, capture_output=True)
    if run.returncode:
        raise RuntimeError((cmd, run.returncode, run.stderr[:500]))
    with fits.open(out, memmap=False) as ff:
        detect = ff["DETECTIONS"].data
        if method == "astrocrab":
            doc = json.loads(run.stdout)
            sky = expand_background(doc)
            test = detect != 255
        else:
            sky = ff["SKY"].data.copy()
            if sky.shape != detect.shape:
                raise ValueError("This benchmark requires full-size NoiseChisel sky output")
            test = np.isfinite(detect) & np.isfinite(sky)
        positive = detect == 1
    out.unlink()
    # Same 8-connectivity and minimum area for the two detection maps.
    labels, _ = ndimage.label(positive, np.ones((3, 3)))
    keep = np.bincount(labels.ravel()) >= MINAREA
    keep[0] = False
    return keep[labels], int(keep.sum()), test, sky


def null_image(base, rng):
    """Gaussian control with a weak gradient, measured scale and approximate
    lag-one correlation of clipped data. All positive footprints are false.
    """
    b, s = location_scale(base)
    x = (base - b) / s
    x[abs(x) > 3] = np.nan
    cov = np.nanmean([np.nanmean(x[1:] * x[:-1]), np.nanmean(x[:, 1:] * x[:, :-1])])
    rho = np.clip(cov / np.nanmean(x * x), 0.0, 0.64)
    t = rho / (1.0 + np.sqrt(1.0 - 2.0 * rho * rho))
    a = rng.normal(size=base.shape)
    kernel = np.array([t, 1.0, t]) / np.sqrt(1.0 + 2.0 * t * t)
    for axis in (0, 1):
        a = ndimage.convolve1d(a, kernel, axis=axis, mode="wrap")
    a += 0.3 * np.linspace(-0.5, 0.5, SIZE)
    a[~np.isfinite(base)] = np.nan
    return (a * s + b).astype("f4"), float(rho)


def inject(base, rng):
    """54 profiles in non-overlapping 97 × 97 boxes. No object avoidance."""
    grid = [(x, y) for y in range(56, SIZE, 112) for x in range(56, SIZE, 112)]
    rng.shuffle(grid)
    result = base.copy()
    _, noise = location_scale(base)
    targets = []
    dy, dx = np.mgrid[-48:49, -48:49]
    for shape, widths in WIDTHS.items():
        for width in widths:
            for peak in PEAKS:
                for _ in range(2):
                    x, y = grid.pop()
                    x += int(rng.integers(-5, 6))
                    y += int(rng.integers(-5, 6))
                    region = (slice(y - 48, y + 49), slice(x - 48, x + 49))
                    pa = rng.uniform(0.0, np.pi)
                    u = dx * np.cos(pa) + dy * np.sin(pa)
                    v = dy * np.cos(pa) - dx * np.sin(pa)
                    if shape == "galaxy":
                        p = np.exp(-np.hypot(u, v / 0.65) / width)
                    elif shape == "halo":
                        p = np.exp(-0.5 * ((np.hypot(u, v) - width) / (0.25 * width)) ** 2)
                    else:
                        p = np.exp(-0.5 * ((v - 0.007 * u * u) / width) ** 2 - 0.5 * (u / 26.0) ** 2)
                    signal = p * (peak * noise)
                    result[region] += signal
                    targets.append((shape, width, peak, region, signal))
    return result, targets


def assess(instrument, k, trial, baseline, targets, presults):
    after, _, observed, sky = presults
    before, _, observed0, sky0 = baseline
    labels, _ = ndimage.label(after, np.ones((3, 3)))
    groups, rows = [], []
    for i, (shape, width, peak, reg, signal) in enumerate(targets):
        ok = np.isfinite(trial[reg]) & np.isfinite(sky[reg]) & np.isfinite(sky0[reg])
        newly_detected = ok & after[reg] & ~before[reg]
        total = signal.sum()
        frac = signal[newly_detected].sum() / total
        net = (signal - (sky[reg] - sky0[reg]))[newly_detected].sum() / total
        # An object in a common island has not been resolved into its own
        # component, even if a large fraction of its flux was recovered.
        ids = labels[reg][newly_detected]
        main = 0
        if ids.size:
            groups_flux = np.bincount(ids, weights=signal[newly_detected])
            main = int(groups_flux.argmax())
        groups.append(main if frac >= 0.20 else 0)
        rows.append(
            {
                "layout": k,
                "index": i,
                "shape": shape,
                "size_px": width,
                "arcsec": width * SCALE[instrument],
                "peak_sigma": peak,
                "observed": signal[ok & observed[reg] & observed0[reg]].sum() / total,
                "overlap_before": signal[ok & before[reg]].sum() / total,
                "fraction": frac,
                "net": net,
                "recovered": int(frac >= 0.20),
            }
        )
    for row, group in zip(rows, groups):
        row["component"] = group
        row["shared"] = int(group > 0 and groups.count(group) > 1)
        yield row


def store(path, rows):
    with path.open("w", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=list(rows[0]), lineterminator="\n")
        writer.writeheader()
        for row in rows:
            writer.writerow(
                {
                    k: (round(float(v), 8) if isinstance(v, (float, np.floating)) else v)
                    for k, v in row.items()
                }
            )


def run(a, instrument, tmp, methods):
    base, rng, info = field(a.root, a.dataset, instrument, "null")
    _, rng2, _ = field(a.root, a.dataset, instrument, "diffuse")
    hdr = header(SIZE, SCALE[instrument], name=instrument)

    def write(img):
        path = tmp / "field.fits"
        fits.writeto(path, img, hdr, overwrite=True)
        return path

    rows, results = [], []

    def evaluate(img, method, param, kind, i, rho):
        r = measure(a, write(img), method, param)
        visible = np.isfinite(img).sum()
        tested = int(r[2].sum())
        rows.append(
            {
                "survey": instrument,
                "method": method,
                "cut": param,
                "kind": kind,
                "layout": i,
                "centres": tested,
                "pixels": visible,
                "area_arcmin2": visible * SCALE[instrument] ** 2 / 3600.0,
                "false_per_mpix": (1e6 * r[1] / visible if kind == "null" else ""),
                "components": r[1],
                "pixels_in_mask": int(r[0].sum()),
                "correlation": rho,
            }
        )
        return r

    for k in range(a.nulls):
        img, rho = null_image(base, rng)
        for method, param in methods:
            evaluate(img, method, param, "null", k, rho)
    if a.layouts:
        original = {(m, p): evaluate(base, m, p, "original", 0, "") for m, p in methods}
        for k in range(a.layouts):
            img, targets = inject(base, rng2)
            for m, p in methods:
                after = evaluate(img, m, p, "inserted", k, "")
                for r in assess(instrument, k, img, original[m, p], targets, after):
                    results.append(dict(survey=instrument, method=m, cut=p, **r))
    store(a.out / f"fields-{instrument}.csv", rows)
    if results:
        store(a.out / f"diffuse-{instrument}.csv", results)
    print(instrument, info["fits_sha256"], len(rows), "maps,", len(results), "injection scores", flush=True)


def options():
    p = parser(__doc__)
    p.add_argument("--binary", required=True, type=Path)
    p.add_argument("--noisechisel", default="astnoisechisel")
    p.add_argument("--nc-config", type=Path)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--cpu", type=int)
    return p


if __name__ == "__main__":
    p = options()
    p.add_argument("--nulls", type=int, default=4)
    p.add_argument("--layouts", type=int, default=4)
    p.add_argument("--grid", action="store_true", help="pilot parameter sweep")
    args = p.parse_args()
    args.binary = args.binary.resolve(strict=True)
    args.out.mkdir(exist_ok=True, parents=True)
    if args.cpu is not None:
        os.sched_setaffinity(0, {args.cpu})
    if args.grid and args.dataset != "pilot":
        p.error("the parameter grid is for pilot fields only")
    methods = [(m, v) for m in DEFAULT for v in (PILOT[m] if args.grid else [DEFAULT[m]])]
    for survey in args.survey:
        with TemporaryDirectory(dir=args.root) as scratch:
            run(args, survey, Path(scratch), methods)
