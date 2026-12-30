"""Drive local single-frame Tools under a private 24-bit X11 display.

Pass a desktop binary and a new scratch directory. The test expects scale
one, at least 1600 x 1000, no window manager, xdotool, xclip, xwd, Pillow,
NumPy and Astropy. Run without network access.
"""

import csv
import importlib.util
import json
import os
from pathlib import Path
import shlex
import struct
import subprocess as sp
import sys
import time
import zipfile

from astropy.io import fits
from astropy.table import Table
import numpy as np
from PIL import Image

if len(sys.argv) != 3:
    raise SystemExit("usage: check-view-actions.py DESKTOP_BINARY NEW_DIRECTORY")
binary, root = (Path(s).resolve() for s in sys.argv[1:])
repo = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("window", repo / "scripts/reader-ab/window.py")
window = importlib.util.module_from_spec(spec)
spec.loader.exec_module(window)
root.mkdir()
with zipfile.ZipFile(repo / "site/examples/night.zip") as archive:
    archive.extractall(root)
original = {p: window.digest(p) for p in (root / "practice").rglob("*") if p.is_file()}
catalogue = root / "stars' local.csv"
catalogue.write_bytes((root / "practice/catalogue.csv").read_bytes())
marker = root / "query.py"
marker.write_text("#!/bin/sh\necho unexpected >> query.log\n")
marker.chmod(0o700)


def wait(message):
    window.wait_for(lambda: message in log.read_text(), "missing " + message, 60)
    time.sleep(0.35)


def act(*commands, delay=0.25):
    sp.run(["xdotool", *map(str, commands)], check=True, timeout=8)
    time.sleep(delay)


def click(x, y, delay=0.25):
    act("mousemove", "--window", wid, x, y, "click", 1, delay=delay)


def key(value):
    act("key", "--clearmodifiers", value)


def start():
    win = window.wait_for(lambda: window.window_of(proc), "missing viewer", 60)
    wait("window is ready")
    # The log precedes the first interactive paint on a slow software GPU.
    def painted():
        header = np.asarray(framebuffer(win).crop((1210, 7, 1265, 35)))
        return header.min() < 150 and header.max() > 230

    window.wait_for(painted, "header is missing")
    act("windowfocus", win)
    key("a")
    return win


def close():
    window.close_window(wid)
    assert proc.wait(10) == 0
    assert not list(root.glob(".astrocrab-tools-*"))


def framebuffer(window_id):
    data = sp.check_output(["xwd", "-silent", "-id", str(window_id)], timeout=5)
    header = struct.unpack(">25I", data[:100])
    assert (header[4], header[5], header[11]) == (1280, 800, 32)
    return Image.frombytes("RGB", (1280, 800), data[header[0] + header[19] * 12 :], "raw", "BGRX", header[12])


def wait_run_button(x, y):
    def visible():
        red, green, blue = framebuffer(wid).getpixel((x, y))
        return red > green + 50 and green > blue + 20

    window.wait_for(visible, f"Run button missing at {x},{y}")


def snap(name):
    act("mousemove", "--window", wid, 720, 20)
    image = framebuffer(wid)
    image.save(root / f"{name}.png")
    return np.asarray(image)[84:768, 2:858].astype(int)


def colours(image):
    red, green, blue = image.transpose((2, 0, 1))
    return (red > blue + 50).sum(), (blue > red + 50).sum()


def saved(name):
    wait("saved " + name)
    path = root / name
    assert path.is_file() and path.stat().st_size
    return path


def copied():
    def read():
        result = sp.run(["xclip", "-o", "-selection", "clipboard"], capture_output=True, text=True, timeout=5)
        return shlex.split(result.stdout) if result.returncode == 0 else None

    return window.wait_for(read, "command missing from clipboard")


night = "practice/night"
prefix = "01-h0-p1."
reserved = root / (prefix + "doctor.json")
reserved.write_text("Keep this file.")
# No --offline here. Q still has to stay local in Tools.
with window.viewer(root, binary, night, "tools", "--catalogue", catalogue.name) as (proc, log):
    wid = start()
    click(1070, 286)  # Save JSON
    click(1046, 286)
    cmd = copied()
    assert cmd[:2] == ["astrocrab", "doctor"] and cmd[-2:] == ["--", "practice/night/01.fits"]
    assert "--catalogue=" + catalogue.name in cmd and "--online" not in cmd
    assert "--part=0" in cmd and "--plane=1" in cmd and "--threads=1" in cmd
    assert "--report=" + prefix + "doctor-1.json" in cmd
    click(909, 286)
    doc = json.loads(saved(prefix + "doctor-1.json").read_text())
    assert reserved.read_text() == "Keep this file."
    fit = next(c for c in doc["checks"] if c["id"] == "astrometry")
    assert fit["status"] == "ok" and fit["measurements"]["associations"] == 14
    snap("health")
    click(1033, 67)
    click(945, 185)
    act("type", "--delay", "25", "practice/night/04.fits")
    click(913, 339)
    comparison = json.loads(saved(prefix + "compare.json").read_text())
    assert comparison["science"]["sha256"] == original[root / night / "01.fits"]
    assert comparison["reference"]["image"]["sha256"] == original[root / night / "04.fits"]
    assert comparison["status"] == "degraded"
    residuals = comparison["residuals"]
    assert residuals["positive"] and residuals["negative"]
    assert min(colours(snap("subtract"))) > 20
    click(956, 575)
    key("ctrl+e")
    selection = root / "01.selection.json"
    window.wait_for(lambda: selection.is_file() and selection.stat().st_size, "no selection")
    target = json.loads(selection.read_text())["target_pixel"]
    first = residuals["candidates"][0]
    assert abs(first["x"] - target["x"]) < 1e-6 and abs(first["y"] - target["y"]) < 1e-6
    key("q")
    key("f")
    click(1109, 67)
    click(430, 426)
    key("ctrl+e")
    selection = root / "01.selection-1.json"
    window.wait_for(lambda: selection.is_file() and selection.stat().st_size, "no cutout selection")
    pixel = json.loads(selection.read_text())
    assert pixel["target_pixel"] == pixel["clicked"] and pixel["mark"] is None
    click(1046, 222)
    cmd = copied()
    assert cmd[1] == "cutout" and "--no-survey" in cmd
    assert abs(float(cmd[-2]) - pixel["sky"]["ra"]) < 1e-8
    assert abs(float(cmd[-1]) - pixel["sky"]["dec"]) < 1e-8
    click(914, 222)
    png = saved(prefix + "cutout.png")
    assert Image.open(png).size == (504, 616)
    snap("cutout")
    click(1172, 67)
    for idx, name in enumerate(("annotate.csv", "annotate.reg", "siril.csv", "annotate.vot", "annotate.png", "view.html")):
        if idx:
            click(987, 165)
            click(950, 197 + 32 * idx)
        click(914, 319)
        output = saved(prefix + name)
        if name == "annotate.csv":
            rows = list(csv.DictReader(output.open()))
            assert sum(r["class"] == "detection" for r in rows) == 16
        elif name == "annotate.reg":
            assert "Region file format: DS9" in output.read_text()
        elif name == "siril.csv":
            assert output.read_text().startswith("ra,dec,name,diameter,mag,type")
        elif name == "annotate.vot":
            assert len(Table.read(output, format="votable")) == len(rows)
        elif name == "annotate.png":
            assert Image.open(output).size == (208, 208)
            snap("field")
        else:
            assert "01.fits" in output.read_text() and str(root) not in output.read_text()
    with catalogue.open("ab") as stream:
        stream.write(b"\n")
    wait(catalogue.name + " changed")
    close()

# A pixel-only field with diffuse patches of opposite sign.
y, x = np.indices((256, 256))
field = np.random.default_rng(42).normal(1000, 1, x.shape)
for xc, yc, amp in [(78, 94, 2.1), (175, 155, -2.1)]:
    field += amp * np.exp(-((x - xc) ** 2 + (y - yc) ** 2) / (2 * 12**2))
fits.writeto(root / "diffuse.fits", field.astype(np.float32))
with window.viewer(root, binary, "diffuse.fits", "deep", "--offline") as (proc, log):
    wid = start()
    click(965, 66)
    click(1071, 232)
    click(916, 232)
    report = json.loads(saved("diffuse-h0-p1.deep.json").read_text())
    assert report["counts"] == {"positive": 1, "negative": 1}
    assert min(colours(snap("footprints"))) > 1000
    with (root / "diffuse.fits").open("ab") as stream:
        stream.write(b" " * 2880)
    wait("diffuse.fits changed")
    assert max(colours(snap("invalidated"))) == 0
    close()

# A different HDU and cube plane must reach the child, including in region mode.
with fits.open(root / night / "01.fits") as hdus:
    extension = fits.ImageHDU(np.stack([hdus[0].data[::-1], hdus[0].data]), header=hdus[0].header)
    fits.HDUList([fits.PrimaryHDU(), extension]).writeto(root / "cube.fits")
with window.viewer(root, binary, "cube.fits", "tiles", "--offline", "--tiles", "--part", "1", "--plane", "2") as (proc, log):
    wid = start()
    click(430, 426)
    click(1046, 222)
    cmd = copied()
    assert cmd[1] == "cutout" and "--part=1" in cmd and "--plane=2" in cmd and "--no-survey" in cmd
    click(914, 222)
    saved("cube-h1-p2.cutout.png")
    click(966, 68)
    click(911, 233)
    snap("region-mode")
    assert "deep ready" not in log.read_text()
    close()

# The active field report deliberately uses a different detector from the
# viewer defaults. Its measured associations belong to one precise cube slice.
def page(path):
    html = path.read_text()
    assert str(root) not in html
    return json.loads(html.split('id="data">', 1)[1].split('</script>', 1)[0])


def local(*args):
    sp.run([binary, *args], cwd=root, check=True, capture_output=True, timeout=60)


def choose_format(index):
    click(987, 165)
    click(950, 197 + 32 * index)


fits_args = ["cube.fits", "--offline", "--threads=1", "--part=1", "--plane=2"]
settings = ["--threshold=250", "--min-size=6", "--match-radius=1.8", "--wcs-error=0.3"]
local("field", *fits_args, *settings, "--catalogue=practice/catalogue.csv", "--report=field.json")
field_file = root / "field.json"
field = json.loads(field_file.read_text())
assert field["counts"]["detections"] == 15 and field["counts"]["matched"] == 14
local("annotate", *fits_args, *settings, "--catalogue=field.json", "--zoom=1", "--png=expected.png")
original.update({p: window.digest(p) for p in (field_file, root / "cube.fits")})
field_args = [*fits_args[3:], "--offline", "--field-report=field.json"]
with window.viewer(root, binary, "cube.fits", "linked", *field_args) as (proc, log):
    wid = start()
    click(1070, 286)
    click(1046, 286)
    cmd = copied()
    assert cmd[1] == "doctor" and "--catalogue=field.json" in cmd and "--threshold=250" in cmd and "--min-size=6" in cmd
    click(909, 286)
    report = json.loads(saved("cube-h1-p2.doctor.json").read_text())
    assert report["part"] == 1 and report["plane"] == 2 and report["reference"]["format"] == "field JSON"
    fit = next(c for c in report["checks"] if c["id"] == "astrometry")
    assert fit["status"] == "ok" and fit["measurements"]["associations"] == 14
    click(1172, 67)
    click(1046, 319)
    cmd = copied()
    assert "--catalogue=field.json" in cmd and all(flag in cmd for flag in settings)
    click(914, 319)
    with saved("cube-h1-p2.annotate.csv").open() as f:
        rows = [r for r in csv.DictReader(f) if r["class"] == "detection"]
    assert len(rows) == field["counts"]["detections"]
    records = {r["id"]: r["name"] for r in field["catalogue"]["objects"]}
    for out, d in zip(rows, field["detections"]):
        assert abs(float(out["x"]) - d["x"]) < 0.001 and abs(float(out["y"]) - d["y"]) < 0.001
        assert out["match_name"] == (records[d["matches"][0]["record_id"]] if d["matches"] else "")
    choose_format(1)
    click(914, 319)
    regions = saved("cube-h1-p2.annotate.reg").read_text()
    assert regions.count("tag={detection}") == len(rows) and "part 1 of the file" in regions
    assert all(" ~ " + name + "}" in regions for name in records.values())
    choose_format(4)
    click(914, 319)
    png = saved("cube-h1-p2.annotate.png")
    assert np.array_equal(np.asarray(Image.open(png)), np.asarray(Image.open(root / "expected.png")))
    choose_format(5)
    click(1040, 254)
    cmd = copied()
    assert cmd[1] == "view" and "--field-report=field.json" in cmd and "--offline" in cmd
    excluded = ("--catalogue", "--online", "--threshold", "--min-size", "--wcs-error", "--match-radius")
    assert not any(a.startswith(excluded) for a in cmd)
    click(910, 254)
    linked = page(saved("cube-h1-p2.view.html"))
    snap("linked-page")
    assert linked["part"] == 1 and linked["plane"] == 2
    evidence = linked["field"]
    for k in ("settings", "counts", "generated_utc"):
        assert evidence[k] == field[k]
    assert evidence["image"]["sha256"] == original[root / "cube.fits"]
    assert evidence["catalogue"]["complete"] is False
    assert evidence["catalogue"]["services"][0]["coverage"] == "unknown"
    assert [r["data"] for r in evidence["catalogue"]["objects"]] == [r["data"] for r in field["catalogue"]["objects"]]
    assert len(evidence["detections"]) == len(rows)
    for got, d in zip(evidence["detections"], field["detections"]):
        assert got["id"] == d["id"] and got["status"] == d["status"]
        assert [m["record_id"] for m in got["matches"]] == [m["record_id"] for m in d["matches"]]
        assert np.isclose(got["measured"]["flux"], d["measured"]["flux"], rtol=1e-10)
    key("bracketleft")
    wait("frame ready cube.fits HDU 1 plane 1")
    click(1040, 319)
    cmd = copied()
    assert "--plane=1" in cmd and "--threshold=5" in cmd and "--min-size=3" in cmd and "--wcs-error=0.5" in cmd
    assert not any(a.startswith(("--field-report", "--catalogue", "--match-radius")) for a in cmd)
    click(910, 319)
    other = page(saved("cube-h1-p1.view.html"))
    assert other["plane"] == 1 and "field" not in other and other["detections"] == 16
    close()

# A pixel-only frame may inherit a catalogue for a future solution. Doctor
# reports the missing WCS. Only an unassociated HTML page is supported.
with fits.open(root / night / "01.fits") as hdus:
    fits.writeto(root / "blank.fits", hdus[0].data)
with window.viewer(root, binary, "blank.fits", "unsolved", "--offline", "--catalogue=practice/catalogue.csv") as (proc, log):
    wid = start()
    click(1070, 286)
    click(915, 286)
    report = json.loads(saved("blank-h0-p1.doctor.json").read_text())
    statuses = {c["id"]: c["status"] for c in report["checks"]}
    assert statuses["wcs"] == "fail" and statuses["astrometry"] == "not_evaluable"
    click(1172, 67)
    click(914, 319)
    choose_format(5)
    click(914, 319)
    snap("unsolved")
    assert not list(root.glob("blank-h0-p1.annotate.*")) and not (root / "blank-h0-p1.view.html").exists()
    click(927, 217)
    key("ctrl+a")
    key("BackSpace")
    click(912, 319)
    pixel = page(saved("blank-h0-p1.view.html"))
    assert pixel["no_sky"] and pixel["catalogue"]["mode"] == "offline" and "field" not in pixel
    close()

# Solve the same unlocated image from a local reference. Tools must follow the
# new FITS, then restore the original and its catalogue on the return trip.
original[root / "blank.fits"] = window.digest(root / "blank.fits")
solve_args = ["--offline", "--catalogue=practice/catalogue.csv", "--reference=practice/night/01.fits"]
with window.viewer(root, binary, "blank.fits", "solved", *solve_args) as (proc, log):
    wait("Field results in ")
    wid = start()
    folder = root / "blank.field"
    solved = folder / "solved.fits"
    evidence = folder / "field.json"
    original.update({p: window.digest(p) for p in (solved, evidence)})
    click(993, 286)
    cmd = copied()
    assert cmd[1] == "doctor" and cmd[-1] == str(solved) and "--catalogue=" + str(evidence) in cmd
    click(1172, 67)
    choose_format(5)
    click(1040, 254)
    cmd = copied()
    assert cmd[1] == "view" and cmd[-1] == str(solved) and "--field-report=" + str(evidence) in cmd
    click(910, 254)
    linked = page(saved("solved-h0-p1.view.html"))
    assert linked["file"] == "solved.fits" and linked["field"]["image"]["sha256"] == original[solved]
    assert linked["field"]["counts"]["matched"] == 14
    snap("solved-page")
    key("g")
    click(1042, 66)  # Original
    wait("frame ready blank.fits HDU 0 plane 1")
    key("a")
    click(905, 67)  # Check
    click(993, 286)
    cmd = copied()
    assert cmd[1] == "doctor" and cmd[-1] == "blank.fits" and "--catalogue=practice/catalogue.csv" in cmd
    assert not any("blank.field/" in arg for arg in cmd)
    close()

# The same path can be replaced before the very first tool runs.
changed = root / "changed.json"
changed.write_bytes(field_file.read_bytes())
with window.viewer(root, binary, "cube.fits", "replaced", *field_args[:-1], "--field-report=changed.json") as (proc, log):
    wid = start()
    replacement = root / "replacement.json"
    replacement.write_bytes(changed.read_bytes() + b"\n")
    replacement.replace(changed)
    click(910, 286)
    click(1172, 67)
    choose_format(5)
    click(910, 254)
    snap("changed-field")
    assert "Tools · doctor ready" not in log.read_text() and "Tools · view ready" not in log.read_text()
    assert not (root / "cube-h1-p2.view-1.html").exists()
    close()


# Two catalogue records at the first star produce one ambiguous group.
# Annotation separates the group into one measured and two catalogue rows.
# The field page retains both records on the same measurement.
with (root / "practice/catalogue.csv").open() as stream:
    first_star = next(csv.DictReader(stream))
with (root / "alternate.csv").open("w") as stream:
    writer = csv.writer(stream)
    writer.writerow(["ra", "dec", "name", "kind"])
    writer.writerow([first_star["ra"], first_star["dec"], "Alternate", "galaxy"])
local("field", *fits_args, *settings, "--catalogue=practice/catalogue.csv",
      "--catalogue=alternate.csv", "--report=multiple.json")
with window.viewer(root, binary, "cube.fits", "group", *field_args[:-1], "--field-report=multiple.json") as (proc, log):
    wid = start()
    click(1172, 67)
    click(914, 319)
    with saved("cube-h1-p2.annotate-1.csv").open() as stream:
        grouped = list(csv.DictReader(stream))
    assert sum(r["position_basis"] == "measured" for r in grouped) == 15
    assert sum(r["class"] == "detection" for r in grouped) == 14
    assert {r["name"] for r in grouped if r["class"] == "ambiguous"} == {"d1", "Alternate", first_star["name"]}
    snap("linked-group")
    choose_format(5)
    click(910, 254)
    evidence = page(saved("cube-h1-p2.view-1.html"))["field"]
    assert evidence["counts"]["ambiguous"] == 1 and len(evidence["detections"]) == 15
    assert len(evidence["catalogue"]["services"]) == 2 and len(evidence["detections"][0]["matches"]) == 2
    close()

# Catch the actual child on Linux and verify Esc reaps it. No shell helper
# stands in for the science binary.
if Path("/proc/self/task").is_dir():
    def children():
        ids = []
        for path in Path(f"/proc/{proc.pid}/task").glob("*/children"):
            try:
                ids.extend(path.read_text().split())
            except FileNotFoundError:
                pass
        return ids

    # Stay below the viewer's 2 MP initial preview threshold so the first
    # keystroke always belongs to the interactive window on a busy CPU.
    noise = np.random.default_rng(29).normal(1000, 1, (1024, 1024))
    fits.writeto(root / "cancel.fits", noise.astype(np.float32))
    with window.viewer(root, binary, "cancel.fits", "cancel", "--offline") as (proc, log):
        wid = start()
        wait_run_button(884, 279)
        click(967, 66)
        wait_run_button(882, 226)
        click(1070, 232)
        wait_run_button(953, 226)  # The wider Run and save has appeared.
        click(1046, 232)
        cmd = copied()
        assert cmd[1] == "deep" and "--report=cancel-h0-p1.deep.json" in cmd
        click(916, 232, delay=0)
        child = window.wait_for(children, "science child never started", 30)[0]
        key("Escape")
        window.wait_for(lambda: child not in children() and not Path("/proc", child).exists(), "child still running")
        assert not (root / "cancel-h0-p1.deep.json").exists()
        # A file touched during the child run must fail publication even
        # when its bytes are unchanged and a valid report was produced.
        click(916, 232, delay=0)
        window.wait_for(children, "second science child never started", 30)
        os.utime(root / "cancel.fits")
        wait("cancel.fits changed")
        assert not (root / "cancel-h0-p1.deep.json").exists()
        close()

assert all(window.digest(path) == digest for path, digest in original.items())
assert not (root / "query.log").exists()
print("PASS native doctor, comparison, cutout, six field exports, signed footprints, "
      "stale inputs, cube, field evidence, solve, original and cancellation")
