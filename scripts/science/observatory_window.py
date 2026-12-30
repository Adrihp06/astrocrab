"""Drive the real Observatory on a private 24-bit X11 screen at scale one.

Use a 1600x1000 or larger display without a window manager. Requires
xdotool, xwd and Pillow. Use a fresh output directory and a desktop binary.
All science inputs come from the synthetic night exercise in this checkout.
"""

import html
import importlib.util
import json
from pathlib import Path
import shutil
import struct
import subprocess as sp
import sys
import time
import zipfile

from PIL import Image

if len(sys.argv) != 3:
    raise SystemExit("usage: observatory_window.py DESKTOP_BINARY NEW_DIRECTORY")
binary, root = (Path(s).resolve() for s in sys.argv[1:])
repo = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("window", repo / "scripts/reader-ab/window.py")
window = importlib.util.module_from_spec(spec)
spec.loader.exec_module(window)
root.mkdir()
with zipfile.ZipFile(repo / "site/examples/night.zip") as archive:
    expected = {f"practice/night/{i:02d}.fits" for i in range(1, 6)} | {
        "practice/README.txt",
        "practice/comparison.csv",
        "practice/catalogue.csv",
    }
    assert len(archive.namelist()) == len(expected) and set(archive.namelist()) == expected
    archive.extractall(root)
original = {root / p: window.digest(root / p) for p in expected}
catalogue = root / "catalogue.csv"
catalogue.write_bytes((root / "practice/catalogue.csv").read_bytes())
marker = root / "query.py"
marker.write_text("#!/bin/sh\necho unexpected >> query.log\n")
marker.chmod(0o700)


def wait(message):
    window.wait_for(lambda: message in log.read_text(), "missing " + message, 60)
    time.sleep(0.35)


def act(*commands):
    sp.run(["xdotool", *map(str, commands)], check=True, timeout=8)
    time.sleep(0.25)


def click(x, y):
    act("mousemove", "--window", wid, x, y, "click", 1)


def key(value):
    act("key", "--clearmodifiers", value)


def enter(value):
    act("type", "--delay", "28", value)


def snapshot(name):
    act("mousemove", "--window", wid, 790, 18)
    data = sp.check_output(["xwd", "-silent", "-id", str(wid)], timeout=5)
    header = struct.unpack(">25I", data[:100])
    assert (header[4], header[5], header[11]) == (1280, 800, 32)
    image = Image.frombytes("RGB", (1280, 800), data[header[0] + header[19] * 12 :], "raw", "BGRX", header[12])
    image.save(root / f"{name}.png")
    return image


def start(proc):
    wid = window.wait_for(lambda: window.window_of(proc), "missing viewer", 30)
    wait("window is ready")
    act("windowfocus", wid)
    key("o")
    return wid


def end(proc):
    window.close_window(wid)
    assert proc.wait(10) == 0


def data(path):
    window.wait_for(lambda: path.exists() and path.stat().st_size, "missing " + str(path))
    return json.loads(path.read_text())


def selection(path):
    key("ctrl+e")
    return data(root / path)


def report(index, count=1):
    pattern = f"*-object-{index}*.html"
    window.wait_for(lambda: len(list(root.glob(pattern))) == count, "no report " + pattern)
    time.sleep(0.35)
    path = max(root.glob(pattern), key=lambda x: x.stat().st_mtime_ns)
    contents = path.read_text()
    assert "<script" not in contents and "default-src 'none'" in contents
    return path, json.loads(html.unescape(contents.split("<pre>", 1)[1].split("</pre>", 1)[0]))


def reject_stale_comparison(changed_file):
    message = changed_file + " changed"
    seen = log.read_text().count(message)
    click(1090, 230)
    click(961, 283)
    enter("practice/night/02.fits")
    click(941, 346)
    window.wait_for(lambda: log.read_text().count(message) > seen, "stale comparison accepted")
    assert "Compared exposure" not in log.read_text()


def reviews(count):
    window.wait_for(lambda: len(list(root.glob("*.review.json"))) == count, "missing review")
    return data(sorted(root.glob("*.review.json"))[-1])


with window.viewer(root, binary, "practice/night", "run", "--offline") as (proc, log):
    wid = start(proc)
    click(945, 213)
    enter(catalogue.name)
    snapshot("setup")
    click(936, 360)
    wait("17 positions · 1 for review · 0 saved")
    target = selection("01.selection.json")
    assert abs(target["sky"]["ra"] - 150) < 0.00001
    assert abs(target["sky"]["dec"] - 2) < 0.00001
    snapshot("shortlist")
    click(1036, 496)
    click(984, 626)  # Variable
    click(925, 529)
    note = "Synthetic target, relative dip in 04 and 05."
    enter(note)
    click(929, 576)
    wait("Saved object 9 · Variable")
    first = reviews(1)
    assert first["decision"]["note"] == note and first["target"]["object"] == 9
    click(1000, 230)
    click(995, 283)
    enter("practice/comparison.csv")
    click(1035, 314)
    wait("Measured object 9")
    snapshot("curve")
    click(1179, 491)  # Fourth plotted point
    wait("frame ready 04")
    clicked = selection("04.selection.json")
    assert abs(clicked["sky"]["ra"] - target["sky"]["ra"]) < 1e-7
    assert abs(clicked["target_pixel"]["x"] - 115) < 0.04
    click(1090, 230)
    click(961, 283)
    enter("practice/night/01.fits")
    click(941, 346)
    wait("Compared exposure 4")
    snapshot("reference")
    click(920, 745)
    record = reviews(2)
    assert record["evidence"]["comparison"]["science_frame"] == 4
    assert record["evidence"]["comparison"]["reference"]["sha256"] == target["sha256"]
    assert record["evidence"]["comparison_stars"]["sha256"] == original[root / "practice/comparison.csv"]
    click(1119, 745)
    path, doc = report(9)
    assert doc["scan_sha256"] == first["target"]["scan_sha256"]
    assert doc["position"]["review"] and doc["position"]["counted"] == 5
    assert doc["decision"] == {"classification": "Variable", "note": note, "saved": True}
    assert [f["sha256"] for f in doc["frames"]] == first["target"]["files_sha256"]
    assert doc["comparison"]["science"]["sha256"] == clicked["sha256"]
    assert any(h["sign"] == "negative" for h in doc["comparison"]["nearby"])
    assert path.read_text().count("data:image/png;base64,") == 3
    points = doc["photometry"]["points"]
    flux = [p["relative_flux"] for p in points]
    assert len(points) == 5
    assert all(abs(a - b) < 0.01 for a, b in zip(flux, [1.015, 1, 1.007, 0.752, 0.754]))
    assert all(p["relative_flux_error"] > 0 for p in points)
    print("relative flux", flux, flush=True)
    checksum = window.digest(path)
    click(1119, 745)
    report(9, 2)
    assert window.digest(path) == checksum
    # Failed retries must not substitute the requested settings for the
    # provenance of the still-visible results.
    click(961, 283)
    key("ctrl+a")
    enter("missing.fits")
    click(941, 346)
    wait("missing.fits is unavailable")
    snapshot("previous-comparison")
    click(1000, 230)
    click(995, 283)
    key("ctrl+a")
    enter("missing.csv")
    click(1035, 314)
    wait("missing.csv is unavailable")
    snapshot("previous-curve")
    click(900, 230)
    click(1119, 575)
    retry_path, retry = report(9, 3)
    for field in ("photometry", "comparison"):
        assert not doc[field]["previous_result"]
        assert retry[field] == {**doc[field], "previous_result": True}
    assert "missing." not in retry_path.read_text()
    key("m")
    click(977, 373)
    wait("frame ready 02")
    image = snapshot("motion")
    # The five sky positions are 8 px apart at 4x on the screen. Check for
    # cyan track rings at the two ends of the line projected into exposure 2.
    for x in (398, 526):
        pixels = (image.getpixel((u, v)) for u in range(x - 9, x + 9) for v in range(417, 435))
        assert any(b > 190 and g > 155 and r < 130 for r, g, b in pixels)
    mover = selection("02.selection.json")
    assert abs(mover["target_pixel"]["x"] - 75) < 0.05
    assert abs(mover["target_pixel"]["y"] - 51) < 0.05
    click(1031, 593)  # Dismiss
    wait("Saved object 5 · Dismissed")
    assert reviews(3)["classification"] == "Dismissed"
    click(1115, 593)
    moving_path, moving = report(5)
    assert moving_path.read_text().count("data:image/png;base64,") == 4
    assert len(moving["track"]["detections"]) == 5
    assert abs(moving["track"]["speed_arcsec_h"] - 480) < 1
    assert "comparison" not in moving and "photometry" not in moving
    key("v")
    returned = selection("02.selection-1.json")
    assert abs(returned["sky"]["ra"] - target["sky"]["ra"]) < 1e-7
    end(proc)

# The non-offline viewer must still keep Observatory local, even on Q.
# The inspector catalogue deliberately contains an extra entry at the target.
inspector = root / "inspector.csv"
inspector.write_text("ra,dec,name\n150,2,Inspector only\n150.006,2.005,Unmatched\n")


def mark_counts(name):
    canvas = snapshot(name).crop((0, 83, 858, 767))
    colours = canvas.getcolors(65536)
    green = sum(n for n, (r, g, b) in colours if g > r + 20 and g > b + 40)
    cyan = sum(n for n, (r, g, b) in colours if b > r + 40 and g > r + 30)
    return green, cyan


with window.viewer(root, binary, "practice/night", "restored", "--catalogue", inspector.name) as (proc, log):
    wid = start(proc)
    key("o")
    for shortcut in "cdl":
        key(shortcut)
    initial = mark_counts("inspector")
    assert all(initial), initial
    key("o")
    assert mark_counts("isolated") == (0, 0)
    key("o")
    assert mark_counts("inspector-restored") == initial
    key("o")
    key("c")
    click(945, 213)
    key("ctrl+a")
    enter(catalogue.name)
    click(936, 360)
    wait("17 positions · 1 for review · 2 saved")
    assert mark_counts("other-catalogue") == (0, 0)
    key("d")
    green, cyan = mark_counts("scan-detection")
    assert not green and 0 < cyan < initial[1]
    click(997, 134)
    snapshot("queues")
    click(941, 225)  # Repeats, starting on a catalogue star
    green, cyan = mark_counts("scan-neighbour")
    assert green and cyan
    key("v")
    key("q")
    click(1115, 575)
    _, restored = report(9, 4)
    assert restored["decision"] == doc["decision"]
    assert "comparison" not in restored and "photometry" not in restored
    # Mutate only the separate test catalogue. The old scan must not write.
    with catalogue.open("ab") as out:
        out.write(b"\n")
    click(920, 575)
    wait("catalogue.csv changed")
    reject_stale_comparison("catalogue.csv")
    assert len(list(root.glob("*.review.json"))) == 3
    end(proc)

# Check stale exposure rejection on disposable copies, never the originals.
changed = root / "changed"
shutil.copytree(root / "practice/night", changed)
with window.viewer(root, binary, changed, "changed", "--offline", "--catalogue", catalogue.name) as (proc, log):
    wid = start(proc)
    click(936, 360)
    wait("17 positions · 1 for review · 0 saved")
    with (changed / "03.fits").open("ab") as out:
        out.write(b" " * 2880)
    click(1115, 575)
    wait("03.fits changed")
    reject_stale_comparison("03.fits")
    assert len(list(root.glob("*.html"))) == 5
    end(proc)

# Colliding windows preserve unsaved notes through a rescan of the same
# exposures. Locate the main button after conflict and draft notices wrap.
def press_main(name):
    image = snapshot(name)
    ys = [
        y for y in range(320, 760)
        if all(r > 140 and g < 95 and b < 60 for r, g, b in (image.getpixel((x, y)) for x in (882, 975)))
    ]
    assert len(ys) >= 10, ys
    click(930, ys[len(ys) // 2])


flags = ("--offline", "--catalogue", catalogue.name)
with window.viewer(root, binary, "practice/night", "draft", *flags) as (proc, log):
    wid = start(proc)
    click(936, 360)
    wait("17 positions · 1 for review · 0 saved")
    click(925, 529)
    enter("my draft")
    mine = wid, log
    with window.viewer(root, binary, "practice/night", "other", *flags) as (other, log):
        wid = start(other)
        click(936, 360)
        wait("17 positions · 1 for review · 0 saved")
        click(925, 529)
        enter("other window")
        click(929, 576)
        wait("Saved object 9")
        end(other)
    wid, log = mine
    act("windowfocus", wid)
    click(929, 576)
    wait("Another window saved this object")
    snapshot("conflict")
    click(1070, 68)
    press_main("rescan")
    wait("17 positions · 1 for review · 1 saved")
    press_main("resolved")
    wait("Saved object 9")
    decisions = [data(path)["decision"]["note"] for path in root.glob("*.review.json")]
    assert len(decisions) == 5 and "my draft" in decisions and "other window" in decisions
    assert not list(root.glob(".astrocrab-*.part"))
    end(proc)

assert not (root / "query.log").exists()
assert all(window.digest(path) == digest for path, digest in original.items())
print("PASS local catalogue, shortlist, WCS, curve, comparison, motion, immutable reviews and reports", flush=True)
