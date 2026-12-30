#!/usr/bin/env python3
"""Exercise Field with real events in a 24-bit Xvfb (at least 1600x1000).

Run on an isolated display with no network. Use a fresh directory, a desktop
build, xwd, xdotool, Astropy, NumPy and Pillow. No online requests are necessary.
The optional failure test refuses to run outside an empty Linux network namespace.
"""
from argparse import ArgumentParser
from contextlib import contextmanager
import gzip
import hashlib
import importlib.util
import json
from pathlib import Path
import shutil
import struct
import subprocess as sp
import time

from astropy.io import fits
import numpy as np
from PIL import Image

from field_lesson import generate

repo = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("window", repo / "scripts/reader-ab/window.py")
window = importlib.util.module_from_spec(spec)
spec.loader.exec_module(window)
parser = ArgumentParser(description=__doc__)
parser.add_argument("binary", type=Path)
parser.add_argument("output", type=Path)
parser.add_argument("--indexes", type=Path, help="directory made by field_index.py (the 'index' subdirectory)")
parser.add_argument("--recording", type=Path, help="optional historical field report for site/sky.fits")
parser.add_argument("--compressed", action="store_true", help="blink GZIP_2 tiles inside a .fits.gz reference")
parser.add_argument("--unreachable", action="store_true", help="test lost network inside unshare -rn")
args = parser.parse_args()
binary = args.binary.resolve(strict=True)
root = args.output.resolve()
root.mkdir()
generate(root)
shutil.copyfile(repo / "site/sky.fits", root / "sky.fits")
if args.recording:
    shutil.copyfile(args.recording, root / "cosmos.json")
reference = "reference.fits"
if args.compressed:
    data, header = fits.getdata(root / reference, header=True)
    packed = fits.CompImageHDU(data=data.copy(), header=header, compression_type="GZIP_2",
                               tile_shape=(32, 64), quantize_level=0)
    packed.writeto(root / "packed.fits")
    reference = "ref.fits.gz"
    (root / reference).write_bytes(gzip.compress((root / "packed.fits").read_bytes(), mtime=0))
# Shift the entire reference while retaining the good relative fit.
data, header = fits.getdata(root / "reference.fits", header=True)
header["CRVAL1"] += 4.0 / 3600.
fits.writeto(root / "shifted-reference.fits", data, header)
orig = {p: hashlib.sha256(p.read_bytes()).hexdigest() for p in root.iterdir()}
(root / "query.py").write_text(window.MOCK)
(root / "query.py").chmod(0o700)
calls = root / "calls.jsonl"
checks = {}


def read(p):
    return json.loads(p.read_bytes())


def act(*commands, delay=0.25):
    sp.run(["xdotool", *map(str, commands)], check=True, timeout=8)
    time.sleep(delay)


def click(x, y):
    act("mousemove", "--window", wid, x, y, "click", 1)


def key(value):
    act("key", "--clearmodifiers", value)


def pixels():
    raw = sp.check_output(["xwd", "-silent", "-id", str(wid)], timeout=5)
    h = struct.unpack(">25I", raw[:100])
    assert (h[4], h[5], h[11]) == (1280, 800, 32)
    return Image.frombytes("RGB", (1280, 800), raw[h[0] + h[19] * 12:], "raw", "BGRX", h[12])


def shot(name):
    act("mousemove", "--window", wid, 776, 17)
    pix = pixels()
    pix.save(root / (name + ".png"))
    return np.asarray(pix)


def wait(msg, timeout=60):
    def predicate():
        text = log.read_text()
        if msg in text:
            return True
        if proc.poll() is not None or "Field analysis:" in text:
            raise RuntimeError(text)
        return False

    window.wait_for(predicate, "awaiting " + msg + " in " + log.name, timeout)
    time.sleep(.35)


@contextmanager
def start(name, image, *flags):
    global proc, log, wid
    print(name, flush=True)
    with window.viewer(root, binary, image, name, *flags) as (proc, log):
        wait("window is ready")
        wid = window.wait_for(lambda: window.window_of(proc), "no viewer")

        def painted():
            header = np.asarray(pixels())[7:35, 1210:1265]
            return header.min() < 150 and header.max() > 230

        window.wait_for(painted, "header missing", 30)
        act("windowfocus", wid)
        try:
            yield
        except Exception:
            shot("error-" + name)
            raise
        window.close_window(wid)
        assert proc.wait(12) == 0


def completed():
    wait("Field results in ")
    folder = Path(log.read_text().split("Field results in ")[-1].splitlines()[0])
    assert folder.parent == root
    info = read(folder / "analysis.json")
    report = read(folder / info["report"])
    assert report["image"]["sha256"] == info["active"]["sha256"]
    assert (folder / info["pairs"]).is_file()
    return folder, info, report


def selection(name="solved", button=False):
    before = set(root.glob(name + ".selection*.json"))
    if button:
        click(1017, 395)
    else:
        key("ctrl+e")
    paths = window.wait_for(lambda: set(root.glob(name + ".selection*.json")) - before, "selection was not saved")
    assert len(paths) == 1
    return read(paths.pop())


with start("local", "target.fits"):
    key("g")
    shot("setup")
    for y, place in [(236, "atlas.csv"), (255, "infrared.csv"), (281, "blue.csv")]:
        click(920, y)
        act("type", "--delay", 18, "--clearmodifiers", place)
        key("Return")
    shot("lists")
    click(925, 430)
    folder, info, report = completed()
    assert info["online"] is False
    assert [a[0] for a in info["commands"]] == ["solve", "field"]
    assert info["star_list"] == "atlas.csv"
    assert np.array_equal(fits.getdata(root / "target.fits"), fits.getdata(folder / "solved.fits"))
    counts = report["counts"]
    assert [counts[k] for k in ("matched", "ambiguous", "unmatched", "requests")] == [162, 1, 6, 0], counts
    quality = report["calibration"]["quality"]
    assert quality["held_out"] >= 30 and quality["held_out_rms_arcsec"] < .12
    checks["local"] = counts
    shot("field")
    click(722, 701)
    shot("three")
    three = selection(button=True)
    assert three["mark"]["field_id"] == 12
    assert {r["band"] for r in three["field"]["records"]} == {"r", "B", "J"}
    assert three["calibration"]["nearest_fit_pixels"] < .1
    click(233, 299)
    shot("ambiguous")
    two = selection()
    assert two["mark"]["field_id"] == 127
    assert two["field"]["detection"]["groups"] == 2 and len(two["field"]["records"]) == 3
    assert two["mark"]["field_status"] == "ambiguous"
    click(83, 738)
    shot("edge")
    edge = selection()
    assert edge["field"]["extrapolated"] and edge["calibration"]["nearest_fit_pixels"] > 40
    click(1102, 188)
    shot("plate")
    click(1003, 188)
    shot("coverage")
    click(910, 188)
    assert not calls.exists()
    # On a 513 px measurement window the d12 field star is numbered d6.
    # A real identify is run locally by the mock. Check the returned data,
    # not just the fact that the program received the correct command.
    click(722, 701)
    key("q")
    window.wait_for(calls.exists, "no point lookup")
    def verified_answer():
        item = selection()
        assert item["mark"]["field_id"] == 12, item["target"]
        return item.get("live_report")
    time.sleep(.8)
    answer = window.wait_for(verified_answer, "the local identify answer was not joined to d12", 20)
    assert answer["basis"] == "measured" and abs(answer["pixel"]["x"] - 867.445) < .001
    assert len(calls.read_text().splitlines()) == 1
    assert str(folder / "solved.fits") in read(calls), calls.read_text()
    shot("point")
    click(927, 482)
    saved = window.wait_for(lambda: next(root.glob("solved.answer*.json"), None), "point answer was not saved")
    point = read(saved)
    assert point["measurement"]["source"]["name"] == "d6"
    assert point["image"]["sha256"] == info["active"]["sha256"]
    for x, ext in [(1025, "html"), (1100, "md")]:
        click(x, 482)
        exported = window.wait_for(lambda: next(root.glob(f"solved.answer*.{ext}"), None),
                                   f"no {ext} report")
        assert "Position coincidences" in exported.read_text() and "867.445" in exported.read_text()
    checks["point"] = "verified identify on local d6 joined to d12 in the full solved image"

with start("open-results", str(folder / "solved.fits"), "--offline"):
    key("g")
    click(983, 65)
    click(963, 177)
    act("type", "--delay", 16, "--clearmodifiers", str((folder / "field.json").relative_to(root)))
    click(950, 240)
    act("type", "--delay", 16, "--clearmodifiers", "atlas.csv")
    click(934, 320)
    wait("Saved reports refused.")
    assert "Opened saved results" not in log.read_text()
    click(940, 244)
    key("ctrl+a")
    act("type", "--delay", 16, "--clearmodifiers", saved.name)
    shot("opening")
    click(931, 324)
    wait("Opened saved results locally.")
    shot("opened")
    picked = selection()
    assert picked["mark"]["name"] == "d12" and picked["field"] == three["field"]
    assert picked["saved_reports"][0]["basis"] == "measured" and picked["live_report"] is None
    checks["open"] = "rejected unrelated input and reopened field + point without network"

with start("replay", str(folder / "solved.fits"), "--offline", "--field-report", str(folder / "field.json")):
    click(722, 701)
    again = selection()
    assert again["field"] == three["field"]
    key("q")
    assert len(calls.read_text().splitlines()) == 1
    checks["replay"] = "identical saved matches, --offline blocked Q"

with start("shift", "offset.fits", "--analyse", "--catalogue", "atlas.csv", "--offline"):
    dest, info, report = completed()
    assert [a[0] for a in info["commands"]] == ["doctor", "solve", "field"]
    assert report["calibration"]["quality"]["held_out_rms_arcsec"] < .12
    checks["header"] = next(c["status"] for c in read(dest / info["header_check"])["checks"]
                            if c["id"] == "astrometry")
    assert checks["header"] in ("warning", "fail")
    click(1102, 188)
    shot("refit")
    click(1039, 68)
    wait("frame ready offset.fits")
    shot("original")

# With multiple lists the first may not contain the stars needed to solve.
(root / "short.csv").write_text("\n".join((root / "atlas.csv").read_text().splitlines()[:4]) + "\n")
with start("choose", "target.fits", "--catalogue", "short.csv", "--catalogue", "atlas.csv", "--offline"):
    dest, info, report = completed()
    assert info["star_list"] == "atlas.csv"
    checks["auto"] = info["star_list"]

with start("image", "target.fits", "--reference", reference, "--catalogue", "atlas.csv", "--offline"):
    dest, info, report = completed()
    checks["image"] = report["calibration"]["quality"]["held_out_rms_arcsec"]
    assert checks["image"] < .1
    if args.compressed:
        storage = read(dest / "solution.json")["reference"]["storage"]
        assert storage["gzip"] and storage["tiles"] == "GZIP_2"
        checks["image_storage"] = storage
    click(1102, 188)
    shot("registered")
    key("b")
    wait("WCS blink")
    first = shot("blink-first")
    diff = 0
    for i in range(6):
        second = shot("blink-second")
        diff = np.count_nonzero(np.any(first[110:740, 30:820] != second[110:740, 30:820], axis=2))
        if diff > 40000:
            break
    assert diff > 40000, "blink never changed the image"
    key("b")
    click(1030, 231)
    shot("compare")
    checks["blink_pixels_changed"] = int(diff)

with start("combined", "target.fits", "--reference", "left.fits", "--reference", "right.fits",
           "--catalogue", "atlas.csv", "--offline"):
    dest, info, report = completed()
    solved = read(dest / "solution.json")
    assert solved["reference"]["kind"] == "fits_set"
    assert solved["reference"]["repeated_positions"] > 10
    assert report["calibration"]["quality"]["held_out_rms_arcsec"] < .1
    assert [f["file"] for f in report["calibration"]["reference"]["frames"]] == ["left.fits", "right.fits"]
    assert report["plate_check"]["status"] == "consistent"
    click(1102, 188)
    key("b")
    wait("WCS blink")
    click(1215, 230)
    click(923, 295)
    shot("combined")
    key("b")
    window.wait_for(lambda: log.read_text().count("WCS blink") == 2, "second exposure not ready", 20)
    key("b")
    click(1050, 262)
    shot("compare-right")
    click(997, 340)
    clipboard = sp.check_output(["xclip", "-selection", "clipboard", "-o"], timeout=4).decode()
    assert "right.fits" in clipboard and "left.fits" not in clipboard
    checks["combined"] = {"blink_references": 2, "compare": "right.fits",
                          "common": solved["reference"]["repeated_positions"],
                          "check_rms": solved["quality"]["held_out_rms_arcsec"]}

with start("conflict", "target.fits", "--reference", "shifted-reference.fits", "--catalogue", "atlas.csv", "--offline"):
    dest, info, report = completed()
    plate = report["plate_check"]
    assert plate["status"] == "conflict" and plate["checks"][0]["max_offset_pixels"] > 2
    assert report["calibration"]["quality"]["held_out_rms_arcsec"] < .1
    assert report["counts"]["pairs"] >= 160 and not info["online"]
    click(722, 701)
    sel = selection()
    assert sel["field"]["plate_check"]["status"] == "conflict"
    assert sel["field"]["detection"]["matches"][0]["sigma"] is None
    click(1102, 188)
    shot("conflict")
    checks["conflict"] = {"max_offset_pixels": plate["checks"][0]["max_offset_pixels"], "pairs": report["counts"]["pairs"]}

if args.indexes:
    with start("blind", "target.fits", "--index-dir", str(args.indexes.resolve()), "--offline"):
        dest, info, report = completed()
        assert report["calibration"]["quality"]["held_out_rms_arcsec"] < .15
        assert report["counts"]["requests"] == 0
        checks["blind"] = report["calibration"]["quality"]["held_out"]
        click(1102, 188)
        shot("index")

if args.recording:
    with start("recording", "sky.fits", "--field-report", "cosmos.json", "--offline"):
        click(224, 673)
        shot("d6")
        d6 = selection("sky")
        assert d6["mark"]["field_id"] == 6 and not d6["field"]["complete"]
        assert any("1622959" in m["name"] for m in d6["field"]["records"])
        checks["d6"] = d6["field"]["detection"]["matches"][0]["offset_arcsec"]
        click(1003, 188)
        shot("services")

if args.unreachable:
    # sysfs may show host devices in a private namespace, /proc/net is process specific.
    devices = [line.split(":")[0].strip() for line in Path("/proc/net/dev").read_text().splitlines()[2:]]
    if devices != ["lo"] or len(Path("/proc/net/route").read_text().splitlines()) > 1:
        raise RuntimeError("Run --unreachable only under unshare -rn with loopback down")
    with start("failure", "sky.fits", "--online", "--analyse"):
        dest, info, report = completed()
        counts = report["counts"]
        assert counts["unobserved"] == counts["detections"] == 72
        # One acquisition pass and an offline match against those same rows.
        assert [a[0] for a in info["commands"] if "--online" in a] == ["field"]
        assert "--offline" in info["commands"][-1]
        attempts = read(dest / "lookup.json")["catalogue"]["services"]
        assert len(attempts) == counts["failed_services"] > 0 and all(s["queried_utc"] for s in attempts)
        assert counts["unmatched"] == counts["requests"] == counts["responses"] == 0
        checks["service_attempts"] = len(attempts)
        checks["lost_network"] = counts
        shot("unavailable")

    # A shifted header and a total outage can happen together. Keep the
    # local evidence when the wider query fails, including all three bands.
    with start("mixed", "offset.fits", "--analyse", "--online", "--all", "--catalogue", "atlas.csv",
               "--catalogue", "infrared.csv", "--catalogue", "blue.csv"):
        dest, info, report = completed()
        commands = info["commands"]
        assert [c[0] for c in commands] == ["doctor", "solve", "field"]
        assert sum("--online" in c for c in commands) == 1 and "--all" in commands[-1]
        counts = report["counts"]
        assert not report["catalogue"]["complete"]
        assert counts["responses"] == 3 and counts["failed_services"] > 0
        for metric in ("matched", "ambiguous", "unmatched", "pairs", "detections"):
            assert counts[metric] == checks["local"][metric]
        click(722, 701)
        mark = selection()
        assert mark["mark"]["field_id"] == 12 and not mark["field"]["complete"]
        assert {r["band"] for r in mark["field"]["records"]} == {"r", "B", "J"}
        shot("mixed")
        checks["mixed"] = counts

assert len(calls.read_text().splitlines()) == 1
assert all(hashlib.sha256(p.read_bytes()).hexdigest() == value for p, value in orig.items())
checks["inputs_unchanged"] = len(orig)
checks["version"] = sp.check_output([binary, "--version"], text=True).strip()
(root / "checks.json").write_text(json.dumps(checks, indent=2) + "\n")
print("Field window checks passed", flush=True)
