#!/usr/bin/env python3
"""Exercise the local cutout contract on the synthetic comparison in site/examples."""
import argparse
import hashlib
import json
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile

from astropy.io import fits
import numpy as np


ROOT = Path(__file__).resolve().parents[1]
DEMO = ROOT / "site/examples/compare"
SCIENCE, REFERENCE = DEMO / "science.fits", DEMO / "reference.fits"
READER = ROOT / "scripts/read-stamps.py"
api = runpy.run_path(str(READER))


def rejected(reason, work, *inputs):
    try:
        api["index"](work, *inputs)
    except ValueError as exc:
        if reason not in str(exc):
            raise
        return
    raise AssertionError(f"missed {reason}")


def run(binary, scratch, name, size, *args):
    out = scratch / name
    cmd = [binary, "compare", SCIENCE, REFERENCE, "--stamps", str(size), "--threads", "1",
           "--output", out, *args]
    p = subprocess.run(cmd, capture_output=True, text=True)
    if p.returncode not in (0, 2):
        raise SystemExit(p.stdout + p.stderr)
    return out


def test(binary, tmp):
    originals = [api["sha"](f) for f in (SCIENCE, REFERENCE)]
    out = run(binary, tmp, "pair", 63)
    command = [sys.executable, READER, out, "--science", SCIENCE, "--reference", REFERENCE]
    result = json.loads(subprocess.check_output(command))
    assert result["calibration_verified"] and not result["simulated_injection"]
    assert result["science"]["original_checked"] and result["reference"]["original_checked"]
    assert result["listed_without_stamp"] == 0 and result["reject_bits"] == 191
    assert [(r["sign"], r["residual"]) for r in result["entries"]] == [("positive", 1), ("negative", 1)]
    assert str(tmp) not in json.dumps(result) and str(ROOT) not in json.dumps(result)
    rejected("input checksum", out, REFERENCE)
    manifest = out / "stamps/manifest.json"
    initial = manifest.read_bytes()
    m = json.loads(initial)
    neg = out / "stamps" / m["files"][1]["file"]
    with fits.open(neg) as hdus:
        finite = np.isfinite(hdus[0].data)
        assert np.any(finite & ((hdus["MASK"].data & 191) != 0))
    positive = out / "stamps" / m["files"][0]["file"]
    data = positive.read_bytes()
    positive.write_bytes(data[:-2880])
    rejected("checksum", out)
    positive.write_bytes(data)
    for reason, changes in [
        ("filename", {"file": "../report.json"}),
        ("mask count", {"valid_pixels": 0}),
        ("origin", {"stamp_first_pixel_in_science_image_fits": [3.2, 1]}),
        ("flux_error", {"flux_error": 0}),
        ("residual", {"residual": 100}),
    ]:
        mod = json.loads(initial)
        mod["files"][0].update(changes)
        manifest.write_text(json.dumps(mod))
        rejected(reason, out)
    for reason, changes in [
        ("simulation", {"simulated_injection": True}),
        ("calibration", {"calibration_verified": False}),
        ("mask", {"mask_reject_bits": 255}),
        ("astrocrab.compare.stamps", {"version": 2}),
    ]:
        manifest.write_text(json.dumps(dict(m, **changes)))
        rejected(reason, out)
    manifest.write_bytes(initial)
    # A consistent digest alone does not establish correct coordinates or units.
    for field, value, reason in [
        ("CANDSIGN", "negative", "CANDSIGN"), ("CRPIX2", -100., "sky position"),
        ("CALVER", False, "CALVER"), ("BUNIT", "mJy", "unit"),
    ]:
        positive.write_bytes(data)
        with fits.open(positive, mode="update") as hdus:
            hdus[0].header[field] = value
        mod = json.loads(initial)
        mod["files"][0]["sha256"] = hashlib.sha256(positive.read_bytes()).hexdigest()
        manifest.write_text(json.dumps(mod))
        rejected(reason, out)
    # Simulated runs can also be partial. Keep both statements in the index.
    fake = run(binary, tmp, "simulated", 255, "--inject", "180,170,30000", "--stamps-max", "1")
    partial = api["index"](fake)
    assert partial["simulated_injection"] and "simulated_injection" in partial["warning_codes"]
    assert not partial["science"]["original_checked"]
    assert len(partial["entries"]) == 1 and partial["listed_without_stamp"] > 0
    assert partial["entries"][0]["valid_pixels"] < 255 * 255
    assert originals == [api["sha"](f) for f in (SCIENCE, REFERENCE)]
    print("Signed IDs, both FITS hashes, WCS, masks, injection and truncation checks passed.")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run without -O to retain all checks")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--scratch", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir=args.scratch) as root:
        test(args.binary.resolve(), Path(root))
