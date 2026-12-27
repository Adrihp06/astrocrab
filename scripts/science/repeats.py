"""Independent exposures, deliberate duplicates and failed archive responses.
The injection stream depends on each archive file's digest. No external
catalogues are queried. The null field has no astronomical sources.
"""

import json
from pathlib import Path
from tempfile import TemporaryDirectory

import numpy as np
from astropy.io import fits
from astropy.wcs import WCS
from diffuse import store
from fields import SCALE, command, field, header, location_scale, parser

N = 208
DITHER = [(0.0, 0.0), (7.4, -5.3), (-9.1, 10.1), (12.2, 9.3), (-11.5, -12.1)]


def star(a, x, y, flux, width):
    """Continuous circular Gaussian, evaluated at pixel centres."""
    yy, xx = np.ogrid[: a.shape[0], : a.shape[1]]
    layer = flux / (2 * np.pi * width**2) * np.exp(-0.5 * ((xx - x) ** 2 + (yy - y) ** 2) / width**2)
    a += layer
    return layer


def catalogue_gap(tmp, ra, dec):
    at = "2025-01-03T02:00:15Z"
    head = {"schema": "astrocrab.unknown", "version": 1}
    records = [
        dict(**head, type="header", detections=1, date=at, not_asked=[]),
        dict(
            **head,
            type="detection",
            row=1,
            x=N / 2 + 1,
            y=N / 2 + 1,
            ra=ra,
            dec=dec,
            group="nobody_has_it",
            unheard=[],
            verdict="not_found",
            outcome={
                "verdict": "not_found",
                "date": at,
                "position": {"ra": ra, "dec": dec},
                "complete": False,
                "pending": [],
                "warning": None,
                "filter": [],
                "matches": [],
                "essential_unanswered": ["simulated"],
                "sources": [
                    {
                        "source": "simulated",
                        "essential": "optical",
                        "coverage_known": False,
                        "status": "failed",
                    }
                ],
            },
        ),
        dict(**head, type="summary", detections=1, not_asked=0),
    ]
    (tmp / "missing.jsonl").write_text("".join(json.dumps(r) + "\n" for r in records))


def as_xy(rows, wcs):
    if not rows:
        return np.empty((0, 2))
    sky = [[v["ra"], v["dec"]] for v in rows]
    return wcs.all_world2pix(sky, 0)


def one_run(args, tmp, survey, layout, rng, samples, null):
    grid = tuple((i, j) for i in range(-60, 61, 40) for j in range(-60, 61, 40))
    coords = np.array(grid, dtype=float) + rng.uniform(-5.0, 5.0, (len(grid), 2)) + N // 2
    snrs = np.repeat([4.0, 7.0, 12.0, 22.0], 4)
    rng.shuffle(snrs)
    files = [f"epoch{k}.fits" for k in range(len(DITHER))]
    centres = N / 2, N / 2
    wcs = WCS(header(N, SCALE[survey]))
    ra, dec = list(wcs.all_pix2world([centres], 0)[0])
    (tmp / "local.csv").write_text("name,ra,dec\nfar,121,-10\n")
    # Change the detector positions without moving the astronomical sky.
    for k, (dx, dy) in enumerate(DITHER):
        hdr = header(N, SCALE[survey], k, dx, dy, survey)
        hdr["EXPID"] = f"exposure{k}"
        a = rng.normal(100.0, 1.0, (N, N)) if null else samples[k].copy()
        if not null:
            sigma = rng.uniform(1.13, 1.63)
            for (x, y), sn in zip(coords, snrs):
                star(a, x + dx, y + dy, sn * np.sqrt(4 * np.pi) * sigma, sigma)
            star(a, N / 2 + dx, N / 2 + dy, 900.0, sigma)
            star(a, N / 2 + dx, 25.0 + dy + 6.0 * k, 600.0, sigma)
            # A stationary PSF in detector coordinates, plus narrow hits.
            star(a, 171.0, 108.0, 750.0, 1.24)
        for _ in range(9):
            x, y = rng.integers(10, N - 10, 2)
            a[y, x] += 1400.0
        fits.writeto(tmp / files[k], a.astype("f4"), hdr, overwrite=True)
    data = command(args.binary, tmp, "investigate", *files, "--catalogue", "local.csv")
    passed = [v for v in data["positions"] if v["review"]]
    xy = as_xy(passed, wcs)
    close = np.linalg.norm(xy[:, None, :] - coords[None, :, :], axis=2) < 2.0
    masked_xy = as_xy([v for v in data["positions"] if v["state"] == "masked_repeat"], wcs)
    masked_close = np.linalg.norm(masked_xy[:, None, :] - coords[None, :, :], axis=2) < 2.0
    known = np.linalg.norm(xy - centres, axis=1) < 2.0
    extras = int((~known & ~close.any(axis=1)).sum()) if not null else len(xy)
    result = {
        "survey": survey,
        "layout": layout,
        "kind": "null_and_cosmics" if null else "injected",
        "eligible": data["eligible"],
        "review": data["for_review"],
        "extra": extras,
        "repeated": data["counts"].get("repeated", 0),
        "masked": len(masked_xy),
        "sensor": data["counts"].get("sensor_pattern", 0),
        "moving": data["counts"].get("motion", 0),
        "ambiguous": data["counts"].get("ambiguous", 0),
        "unassessed": data["counts"].get("unassessed", 0),
        "central": int(known.any()),
        "moving_true": 0,
        "sensor_true": 0,
        "duplicate": 0,
        "failed_service": 0,
    }
    if null:
        return result, []
    # Recover the specific moving and sensor controls, not just any track.
    moving = as_xy([v for v in data["positions"] if v["state"] == "motion"], wcs)
    defect = as_xy([v for v in data["positions"] if v["state"] == "sensor_pattern"], wcs)
    path = [(N / 2, 25.0 + 6.0 * k) for k in range(5)]
    sensor = [(171.0 - dx, 108.0 - dy) for dx, dy in DITHER]
    result["moving_true"] = int(any((np.linalg.norm(moving - q, axis=1) < 2.0).any() for q in path))
    result["sensor_true"] = int(any((np.linalg.norm(defect - q, axis=1) < 2.0).any() for q in sensor))
    if layout < 4:
        dup = command(args.binary, tmp, "investigate", *files, files[0], "--sky", ra, dec)
        catalogue_gap(tmp, ra, dec)
        partial = command(args.binary, tmp, "investigate", *files, "--unknown", "missing.jsonl")
        assert dup["eligible"] == data["eligible"]
        assert dup["frames"][-1]["provenance"]["excluded"]
        assert partial["for_review"] == 0 and partial["positions"][0]["catalogue"] == "incomplete_catalogues"
        result.update(duplicate=1, failed_service=1)
    hits = [
        {
            "survey": survey,
            "layout": layout,
            "index": i,
            "snr": sn,
            "hit": int(ok),
            "masked": int(masked_close[:, i].any() and not ok),
        }
        for i, (sn, ok) in enumerate(zip(snrs, close.any(axis=0)))
    ]
    return result, hits


def simulate(a, survey, tmp):
    image, rng, _ = field(a.root, a.dataset, survey, "series")
    rows, hits = [], []
    for k in range(a.layouts):
        samples = []
        # Random patches, including crowding, source wings, holes and edges.
        # Distinct cells avoid reuse of input pixels within the same series.
        for cell in rng.permutation(16)[:5]:
            x, y = (cell % 4) * 224, (cell // 4) * 224
            stamp = image[y : y + N, x : x + N]
            b, s = location_scale(stamp)
            samples.append(100.0 + (stamp - b) / s)
        for null in [False, True]:
            values, trials = one_run(a, tmp, survey, k, rng, samples, null)
            rows.append(values)
            hits.extend(trials)
    store(a.out / f"repeats-{survey}.csv", rows)
    store(a.out / f"recovery-{survey}.csv", hits)
    print(
        survey,
        len(hits),
        "injections",
        sum(v["hit"] for v in hits),
        "recovered",
        sum(v["extra"] for v in rows if v["kind"] == "null_and_cosmics"),
        "false on nulls",
        flush=True,
    )


if __name__ == "__main__":
    p = parser(__doc__)
    p.add_argument("--binary", required=True, type=Path)
    p.add_argument("--out", required=True, type=Path)
    p.add_argument("--layouts", type=int, default=16)
    a = p.parse_args()
    a.binary = a.binary.resolve(strict=True)
    a.out.mkdir(exist_ok=True, parents=True)
    for survey in a.survey:
        with TemporaryDirectory(dir=a.root) as d:
            simulate(a, survey, Path(d))
