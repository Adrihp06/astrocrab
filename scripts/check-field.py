"""Cross-check whole-field detections, WCS and every association offline.

Use the bundled FITS frame and synthetic catalogues with a deterministic seed.
Requires Python 3.11+, NumPy and Astropy. No survey downloads or network calls.
"""

import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

import astropy.units as u
from astropy.coordinates import SkyCoord
from astropy.io import fits
from astropy.wcs import WCS
import numpy as np


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def run(binary, image, work, *args):
    cmd = [binary, "field", image, "--threads", "1", "--offline", "--limit", "0", *args]
    start = time.monotonic()
    subprocess.run(cmd, check=True, cwd=work, capture_output=True, timeout=120)
    return time.monotonic() - start


def check(binary, n, work):
    image = Path(__file__).resolve().parents[1] / "site" / "sky.fits"
    digest = sha(image)
    wcs = WCS(fits.getheader(image))
    centre = SkyCoord(*wcs.all_pix2world([[128.5, 128.5]], 1)[0], unit="deg")
    rng = np.random.default_rng(7441)
    records = centre.directional_offset_by(rng.uniform(0, 360, n) * u.deg,
                                           46 * np.sqrt(rng.random(n)) * u.arcsec)
    options = []
    for j in range(3):
        file = work / f"source-{j}.csv"
        with file.open("w", newline="") as stream:
            writer = csv.writer(stream)
            writer.writerow(["ra", "dec", "name", "source", "kind", "mag", "band", "note"])
            for index in range(j, n, 3):
                writer.writerow([records.ra.deg[index], records.dec.deg[index], f"s{index}", f"sample-{j}",
                                 "star", 18 + index % 20 / 10, "G", f"input, {index}"])
        options.extend(["--catalogue", file])
    seconds = run(binary, image, work, *options, "--report", "field.json", "--save-catalogue", "catalogue.json")
    report = json.loads((work / "field.json").read_bytes())
    dets = report["detections"]
    assert len(dets) == 72 and report["counts"]["records"] == n
    assert report["image"]["sha256"] == digest
    assert report["counts"]["requests"] == 0
    assert report["counts"]["responses"] == 3
    objects = report["catalogue"]["objects"]
    coords = np.array([[d["x"], d["y"]] for d in dets])
    sky = SkyCoord(wcs.all_pix2world(coords, 1), unit="deg")
    actual = SkyCoord([[d["ra"], d["dec"]] for d in dets], unit="deg")
    max_wcs = np.max(sky.separation(actual).arcsec)
    assert max_wcs < 1e-6
    radius = report["settings"]["match_radius_arcsec"]
    worst = 0.0
    pairs = 0
    reverse = [[] for _ in range(n)]
    for p, det in zip(sky, dets):
        separations = p.separation(records).arcsec
        expected, = np.nonzero(separations <= radius)
        matches = det["matches"]
        assert len(matches) == len(expected)
        by_name = {}
        for match in matches:
            row = objects[match["record_id"] - 1]
            i = int(row["name"][1:])
            assert row["source"] == f"sample-{i % 3}"
            assert row["data"][7] == f"input, {i}"
            by_name[i] = match["offset_arcsec"]
            reverse[match["record_id"] - 1].append(det["id"])
        assert set(expected) == set(by_name)
        for i in expected:
            worst = max(worst, abs(by_name[i] - separations[i]))
        pairs += len(matches)
    assert all(row["detection_ids"] == ids for row, ids in zip(objects, reverse))
    assert pairs == report["counts"]["pairs"] and worst < 1e-6
    run(binary, image, work, "--catalogue", "catalogue.json", "--report", "replay.json")
    replay = json.loads((work / "replay.json").read_bytes())
    assert replay["counts"] == report["counts"]
    assert sha(image) == digest
    return {"records": n, "detections": len(dets), "pairs": pairs, "field_seconds": round(seconds, 3),
            "max_wcs_arcsec": float(max_wcs), "max_offset_error_arcsec": float(worst)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--records", type=int, default=10000)
    args = parser.parse_args()
    if args.records < 3:
        parser.error("provide at least three records")
    root = Path(os.environ.get("TMPDIR", str(Path.home() / ".cache")))
    root.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=root) as work:
        print(json.dumps(check(args.binary.resolve(strict=True), args.records, Path(work)), indent=2))


if __name__ == "__main__":
    main()
