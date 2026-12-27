"""Verify the shipped offline examples, saved records, and example commands."""

import argparse
import csv
import hashlib
import json
import math
import os
import subprocess as sp
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZipFile

from jsonschema import Draft202012Validator

SITE = Path(__file__).resolve().parents[1] / "site"
SCHEMA = json.loads((SITE / "manual/records.schema.json").read_text())
Draft202012Validator.check_schema(SCHEMA)
validator = Draft202012Validator(SCHEMA)


def check(doc):
    errors = list(validator.iter_errors(doc))
    if errors:
        if "schema" in doc:
            key = doc["schema"].removeprefix("astrocrab.").replace(".", "_")
            if key in SCHEMA["$defs"]:
                validator.evolve(schema=SCHEMA["$defs"][key]).validate(doc)
        raise errors[0]
    if "schema" in doc and "version" in doc:
        assert not validator.is_valid({**doc, "version": -1})
        assert not validator.is_valid({**doc, "schema": "unknown"})
        print(doc["schema"], doc["version"])
    return doc


def reject(doc, keys, value):
    import copy

    bad = copy.deepcopy(doc)
    p = bad
    for k in keys[:-1]:
        p = p[k]
    p[keys[-1]] = value
    assert not validator.is_valid(bad), keys


def exercise(binary, base):
    with ZipFile(SITE / "examples/night.zip") as zipped:
        assert sorted(zipped.namelist()) == sorted(
            [
                "practice/" + x
                for x in [
                    "README.txt",
                    "catalogue.csv",
                    "comparison.csv",
                    *(f"night/{i:02}.fits" for i in range(1, 6)),
                ]
            ]
        )
        zipped.extractall(base)
    work = base / "practice"
    sky = SITE / "sky.fits"
    diffuse = SITE / "examples/diffuse.fits"
    files = sorted((work / "night").glob("*.fits"))

    def digests():
        return [hashlib.sha256(f.read_bytes()).digest() for f in [sky, diffuse, *files]]

    before = digests()

    def run(*cmd, accept=(0,)):
        r = sp.run(
            [binary, *cmd],
            check=False,
            env={**os.environ, "ASTROCRAB_DATA": str(base / "data"), "XDG_CONFIG_HOME": str(base / "config")},
            cwd=work,
            capture_output=True,
            timeout=60,
        )
        if r.returncode not in accept:
            raise RuntimeError(f"{cmd[0]} exited {r.returncode}: {r.stderr[:400]}")
        return r.stdout

    def saved(name):
        return check(json.loads((work / name).read_bytes()))

    def report(*cmd, accept=(0,)):
        return check(json.loads(run(*cmd, "--json", accept=accept)))

    report("image", sky)
    sources = [check(json.loads(line)) for line in run("detect", sky, "--json").splitlines()]
    assert len(sources) == 72
    report("doctor", sky, accept=(4,))
    run("annotate", sky, "--offline", "--report", "field.json")
    saved("field.json")
    run("identify", sky, "--pixel", "50", "35", "--offline", "--report", "d6.json")
    saved("d6.json")
    for mode in ("investigate", "photometry"):
        out = "candidates.csv" if mode == "investigate" else "curve.csv"
        name = "evidence.json" if mode == "investigate" else "curve.json"
        opts = (
            ["--catalogue", "catalogue.csv", "--review"]
            if mode == "investigate"
            else ["--sky", "150", "2", "--references", "comparison.csv", "--radius", "5"]
        )
        run(mode, "night", *opts, "--csv", out, "--report", name, accept=(0, 2))
        d = saved(name)
        with (work / out).open(newline="") as f:
            rows = list(csv.DictReader(f))
        if mode == "investigate":
            assert d["eligible"] == 5 and d["for_review"] == 1 and d["counts"]["motion"] == 1
            assert len(rows) == 1 and rows[0]["clean_repeats"] == "5" and rows[0]["state"] == "repeated"
            assert abs(float(rows[0]["ra"]) - 150) < 0.00001 and abs(float(rows[0]["dec"]) - 2) < 0.00001
            reject(d, ("positions", 0, "review"), "yes")
            reject(d, ("frames", 1, "plane"), 0)
        else:
            assert len(rows) == len(d["points"]) == 5
            for row, expected in zip(rows, [1.015, 1.0, 1.007, 0.752, 0.754], strict=True):
                assert math.isclose(float(row["relative_flux"]), expected, abs_tol=0.00051)
            reject(d, ("points", 0, "relative_flux"), "unmeasured")
    stack = report("stack", "night", "--combine", "clipped", "-o", "field.fits")
    assert (stack["finite_pixels"], stack["full_support"]) == (43264, 28988)
    assert [r["method"] for r in stack["inputs"]] == ["reference"] + ["wcs"] * 4
    reject(stack, ("inputs", 1, "grid_error_px"), -1)
    fit = report("stack", "night", "--align", "stars", "--combine", "clipped", "-o", "stars.fits")
    second = fit["inputs"][1]
    assert second["matches"] == 15 and second["rms_px"] < 0.02
    assert all(abs(dx - expected) < 0.01 for dx, expected in zip(second["shift_px"], [-7, 4]))
    reject(fit, ("inputs", 1, "applied_px"), [0])
    for method, flags in [("unsharp", ["--amount", "0.6"]), ("rl", ["--iterations", "4"])]:
        path = method + ".fits"
        detail = report("restore", "field.fits", "--method", method, "--fwhm", "3", *flags, "-o", path)
        assert detail["display_only"] and detail["unfiltered_hdu"] == 1
        reject(detail, ("display_only",), False)
        reject(detail, ("region",), [1, 1, 0, 0])
        run("detect", path, "--part", "1")
        run("view", path, "--part", "1", "--offline", "--no-open", "-o", method + ".html")
    report("moving", *files, accept=(0, 2))
    report("compare", files[0], files[1], accept=(0, 2, 4))
    report("compare", sky, sky, accept=(2, 4))
    run("view", "night/01.fits", "--catalogue", "catalogue.csv", "--offline", "--no-open", "-o", "first.html")
    run(
        "deep",
        diffuse,
        "--sky-level",
        "100",
        "--scales",
        "9,17,33",
        "--zero-point",
        "24",
        "--map",
        "mask.fits",
        "--report",
        "layer.json",
        "--ds9",
        "bounds.reg",
    )
    d = saved("layer.json")
    assert len(d["regions"]) == 2 and {r["sign"] for r in d["regions"]} == {"positive", "negative"}
    reject(d, ("regions", 0, "runs", 0), [0, 1, 1])
    run("view", diffuse, "--deep", "layer.json", "--offline", "--no-open", "-o", "map.html")
    assert all("default-src 'none'" in (work / name).read_text() for name in ("map.html", "first.html"))
    assert before == digests()
    print("All examples passed. The seven input FITS files are unchanged.")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument(
        "records", type=Path, nargs="*", help="optional extra JSON documents, including viewer exports"
    )
    args = p.parse_args()
    base = Path(os.environ.get("TMPDIR", str(Path.home() / ".cache")))
    base.mkdir(exist_ok=True, parents=True)
    with TemporaryDirectory(dir=base) as directory:
        exercise(args.binary.resolve(strict=True), Path(directory))
    for file in args.records:
        check(json.loads(file.read_bytes()))
