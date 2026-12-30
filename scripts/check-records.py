"""Verify the shipped offline examples, saved records, and example commands."""

import argparse
import csv
import hashlib
import html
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

    with ZipFile(SITE / "examples/field.zip") as zipped:
        names = {"left.fits", "right.fits", "README.txt", "target.fits", "offset.fits", "reference.fits", "atlas.csv", "blue.csv", "infrared.csv"}
        assert sorted(zipped.namelist()) == sorted("field/" + name for name in names)
        zipped.extractall(work)
    inputs = sorted((work / "field").glob("*"))
    hashes = [hashlib.sha256(p.read_bytes()).digest() for p in inputs]
    run("solve", "field/target.fits", "--offline", "--catalogue", "field/atlas.csv", "--threads", "1",
        "--output", "solved.fits", "--report", "solution.json")
    solution = saved("solution.json")
    assert solution["quality"]["held_out"] == 40
    for side in ("left", "right"):
        run("solve", "field/target.fits", "--offline", "--threads", "1",
            "--reference", f"field/{side}.fits", "--output", f"{side}.fits", accept=(1,))
        assert not (work / f"{side}.fits").exists()
    run("solve", "field/target.fits", "--offline", "--threads", "1",
        "--reference", "field/left.fits", "--reference", "field/right.fits",
        "--output", "combined.fits", "--report", "combined.json")
    combined = saved("combined.json")
    assert combined["reference"]["kind"] == "fits_set" and combined["reference"]["repeated_positions"] > 10
    assert combined["quality"]["held_out_rms_arcsec"] < .1
    run("field", "combined.fits", "--offline", "--solution", "combined.json", "--threads", "1",
        "--catalogue", "field/atlas.csv", "--report", "combined-field.json")
    joint = saved("combined-field.json")
    assert [r["file"] for r in joint["calibration"]["reference"]["frames"]] == ["left.fits", "right.fits"]
    check_plate = joint["plate_check"]
    assert check_plate["status"] == "consistent" and check_plate["checks"][0]["associations"] >= 160
    assert check_plate["checks"][0]["max_offset_pixels"] < .05

    # A common offset can leave the relative comparison with the FITS set
    # looking excellent. Query a separate shifted list with a generous
    # association radius so that there are real pairs to inspect.
    for delta, expected in ((8 / 3600, "conflict"), (3, "unverified")):
        with (work / "field/atlas.csv").open() as master, (work / f"{expected}.csv").open("w") as out:
            source = csv.DictReader(line for line in master if not line.startswith("#"))
            writer = csv.DictWriter(out, source.fieldnames)
            writer.writeheader()
            for row in source:
                row["ra"] = (float(row["ra"]) + delta) % 360
                writer.writerow(row)
        run("field", "combined.fits", "--offline", "--solution", "combined.json", "--threads", "1",
            "--catalogue", f"{expected}.csv", "--report", f"{expected}.json", "--csv", f"pairs-{expected}.csv",
            "--match-radius", "10", accept=(3,) if expected == "conflict" else (0,))
        case = saved(f"{expected}.json")
        assert case["plate_check"]["status"] == expected
        with (work / f"pairs-{expected}.csv").open() as fp:
            assert {r["plate_check"] for r in csv.DictReader(fp)} == {expected}
        if expected == "conflict":
            pairs = [p for d in case["detections"] for p in d["matches"]]
            assert len(pairs) >= 160 and all(p["sigma"] is None for p in pairs)
            assert 4.2 < case["plate_check"]["checks"][0]["max_offset_pixels"] < 4.4
            case["plate_check"] = check_plate
            pairs[0]["sigma"] = 0.0001
            (work / "edited.json").write_text(json.dumps(case))
            run("view", "combined.fits", "--field-report", "edited.json", "--offline", "--no-open", "-o", "checked.html")
            body = (work / "checked.html").read_text().split('id="data">', 1)[1].split("</script>", 1)[0]
            displayed = json.loads(body)["field"]
            assert displayed["plate_check"]["status"] == "conflict"
            assert all(p["sigma"] is None for d in displayed["detections"] for p in d["matches"])
    reject(solution, ("quality", "held_out_rms_arcsec"), -1)
    run("field", "solved.fits", "--offline", "--solution", "solution.json", "--threads", "1",
        "--catalogue", "field/atlas.csv", "--catalogue", "field/infrared.csv", "--catalogue", "field/blue.csv",
        "--report", "matched.json", "--save-catalogue", "raw.json", "--save-stars", "stars.json",
        "--csv", "pairs.csv", "--limit", "0")
    doc = saved("matched.json")
    assert doc["plate_check"]["status"] == "consistent"
    assert doc["plate_check"]["excluded_services"] == [1]
    assert {row["service_id"] for row in doc["plate_check"]["checks"]} == {2, 3}
    assert doc["discover"]["review_ids"] == [23, 72, 47, 149, 21]
    assert doc["detections"][162]["discovery"]["reasons"] == ["outside_check_area"]
    reject(doc, ("detections", 0, "discovery", "state"), "confirmed")
    reject(doc, ("discover", "review_ids"), [1, 1])

    # The same small internal residual is possible in the wrong sky region.
    # Shift the fitting list as a whole, leaving both check lists untouched.
    for delta, expected in ((4 / 3600, "conflict"), (3, "unverified")):
        stem = "biased-" + expected
        with (work / "field/atlas.csv").open() as master, (work / f"{stem}.csv").open("x") as out:
            out.write(f"# astrocrab-cone {(359.979 + delta) % 360} 36.85 2000\n")
            rows = csv.DictReader(line for line in master if not line.startswith("#"))
            writer = csv.DictWriter(out, rows.fieldnames)
            writer.writeheader()
            for row in rows:
                row["ra"] = (float(row["ra"]) + delta) % 360
                writer.writerow(row)
        run("solve", "field/target.fits", "--offline", "--catalogue", stem + ".csv", "--threads", "1",
            "--output", stem + ".fits", "--report", stem + ".json")
        run("field", stem + ".fits", "--offline", "--solution", stem + ".json", "--threads", "1",
            "--catalogue", stem + ".csv", "--catalogue", "field/infrared.csv", "--catalogue", "field/blue.csv",
            "--report", stem + "-field.json", "--discover", accept=(3,))
        biased = saved(stem + "-field.json")
        assert biased["calibration"]["quality"]["held_out_rms_arcsec"] < .1
        assert biased["plate_check"]["status"] == expected
        assert biased["discover"]["review_ids"] == []
        assert "plate_" + expected in biased["discover"]["blocked_by"]
    run("field", "solved.fits", "--offline", "--solution", "solution.json", "--catalogue", "field/atlas.csv",
        "--report", "self-only.json")
    assert saved("self-only.json")["plate_check"]["status"] == "unverified"
    run("field", "solved.fits", "--offline", "--catalogue", "field/atlas.csv", "--catalogue", "field/blue.csv",
        "--report", "no-origin.json")
    assert saved("no-origin.json")["plate_check"]["status"] == "unverified"
    altered = json.loads((work / "solution.json").read_text())
    altered["reference"]["sources"] = ["renamed"]
    (work / "altered.json").write_text(json.dumps(altered))
    run("field", "solved.fits", "--offline", "--solution", "altered.json", "--catalogue", "field/atlas.csv", accept=(1,))
    counts = doc["counts"]
    assert [counts[k] for k in ("matched", "ambiguous", "unmatched", "unobserved")] == [162, 1, 6, 0]
    assert doc["detections"][11]["source_count"] == 3 and doc["detections"][126]["status"] == "ambiguous"
    assert len(saved("raw.json")["catalogue"]["objects"]) == counts["records"]
    assert saved("stars.json")["catalogue"]["objects"]
    reject(doc, ("detections", 0, "status"), "new")
    reject(doc, ("catalogue", "services", 0, "status"), "absent")
    run("view", "solved.fits", "--field-report", "matched.json", "--no-open", "--offline", "-o", "matched.html")
    point = report("identify", "solved.fits", "--offline", "--threads", "1",
                   "--pixel", "867.445", "65.897", accept=(0, 3))
    assert point["measurement"]["window"]["whole_image"] is False
    assert point["measurement"]["source"]["name"] == "d6"

    def review(data):
        (work / "selected.json").write_text(json.dumps(data))
        run("view", "solved.fits", "--field-report", "matched.json", "--no-open", "--offline",
            "--identify", "selected.json", "-o", "joined.html")
        page = (work / "joined.html").read_text().split('id="data">', 1)[1].split("</script>", 1)[0]
        return json.loads(page)

    merged = review(point)
    assert merged["reports"][0]["to"] == "d12" and merged["marks"][11]["reports"][0]["basis"] == "measured"
    assert not merged["marks"][5].get("reports")
    point["measurement"]["source"]["name"] = "d12"
    assert not review(point)["reports"][0]["joined"]
    point["measurement"]["source"]["name"] = "d6"
    point["measurement"]["source"]["x"] += 1
    assert not review(point)["reports"][0]["joined"]
    assert [hashlib.sha256(p.read_bytes()).digest() for p in inputs] == hashes

    field = {"position": {"ra": 10, "dec": 1}, "sources": [{"source": "pgc", "status": "empty", "coverage_known": True}],
             "host": None, "possible_hosts": [], "complete": True}
    (work / "scope.json").write_text(json.dumps(field))
    scope = report("host", "scope.json")
    assert scope["catalogue_evidence"]["action"] == "check_missing_catalogues"
    reject(scope, ("association",), "confirmed")
    reject(scope, ("action",), False)
    reject(scope, ("review",), [1])
    outcome = check(json.loads((SITE.parent / "tests/samples/identify_d6_answer.json").read_bytes()))
    outcome["sources"][0]["inside_footprint"] = False
    components = [{"source": "a", "redshift": 0.1}, {"source": "b", "redshift": None}]
    outcome["host"]["merged_from"] = components
    outcome["possible_hosts"][0]["merged_from"] = list(map(dict, components))
    check(outcome)
    reject(outcome, ("sources", 0, "inside_footprint"), "unknown")
    reject(outcome, ("host", "merged_from", 1, "redshift"), "missing")
    reject(outcome, ("possible_hosts", 0, "merged_from", 1, "redshift"), False)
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
    # A structural exercise using two same-sized practice frames only.
    calib = report("calibrate", files[0], "--bias", files[1], "-o", "calibrated.fits")
    reject(calib, ("calibration", "masked"), -1)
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
    run("deep", "night", "--threads", "1", "--coadd", "joint.fits", "--sky-map", "sky.fits",
        "--streams", "--multiscale-sky", "--mesh-size", "40", "--scales", "9,17",
        "--stream-map", "ridge.fits", "--depth-map", "depth.fits", "--zero-point", "25",
        "--aperture-px", "6", "--inject", "8", "--seed", "41", "--report", "deep.json")
    joint = saved("deep.json")
    assert joint["joint"]["used"] == 5 and joint["joint"]["groups"] == [3, 2]
    assert joint["image"]["sha256"] == hashlib.sha256((work / "joint.fits").read_bytes()).hexdigest()
    assert joint["injections"]["recovered"] == 5 and joint["injections"]["placed"] == 8
    assert abs(joint["depth"]["median_mag_arcsec2"] - 24.819) < .002 and not joint["regions"]
    reject(joint, ("joint", "groups"), [5, 0])
    reject(d, ("image", "sha256"), None)
    run("view", "joint.fits", "--deep", "deep.json", "--offline", "--no-open", "-o", "joint.html")
    assert before == digests()
    print("All examples passed. The input FITS files and field catalogues are unchanged.")


def check_extra(file):
    if file.suffix.lower() == ".html":
        body = file.read_text(encoding="utf-8")
        _, sep, after = body.partition("<summary>Object data · JSON</summary><pre>")
        payload, end, _ = after.partition("</pre>")
        if not sep or not end:
            raise ValueError(f"{file.name} does not contain an Observatory object export")
        d = check(json.loads(html.unescape(payload)))
        assert d["schema"] == "astrocrab.view.object"
    else:
        d = check(json.loads(file.read_bytes()))
    if d.get("schema") == "astrocrab.view.review":
        reject(d, ("decision", "class"), 7)
        reject(d, ("target", "object"), 0)
        reject(d, ("target", "files_sha256", 0), "invalid")
    if d.get("schema") == "astrocrab.view.object":
        reject(d, ("decision", "saved"), "false")
        reject(d, ("position", "review"), "no")
        for key in ("comparison", "photometry"):
            if key in d:
                reject(d, (key, "previous_result"), 1)
    if d.get("schema") == "astrocrab.view.aperture":
        reject(d, ("aperture", "flux"), "unknown")
        reject(d, ("aperture", "flags"), True)
    if d.get("schema") == "astrocrab.view.selection" and "pixel" in d:
        reject(d, ("pixel", "x"), 0)
        reject(d, ("pixel", "value"), "missing")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument(
        "records", type=Path, nargs="*", help="extra JSON documents or Observatory HTML exports"
    )
    args = p.parse_args()
    base = Path(os.environ.get("TMPDIR", str(Path.home() / ".cache")))
    base.mkdir(exist_ok=True, parents=True)
    with TemporaryDirectory(dir=base) as directory:
        exercise(args.binary.resolve(strict=True), Path(directory))
    for file in args.records:
        check_extra(file)
