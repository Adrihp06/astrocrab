"""Test explicit region-to-plane loading in a private, offline X11 window.

Use a 24-bit Xvfb display at 1650x1050 with no window manager, xwd, xdotool,
Pillow, NumPy and Astropy. Pass a desktop binary and a new scratch directory.
"""

import importlib.util
import json
import math
from pathlib import Path
import struct
import subprocess as sp
import sys
import time
import zipfile

from astropy.io import fits
import numpy as np
from PIL import Image

if len(sys.argv) not in (3, 4) or sys.argv[3:] not in ([], ["--wide"]):
    raise SystemExit("usage: check-view-full.py DESKTOP_BINARY NEW_DIRECTORY [--wide]")
binary, root = (Path(s).resolve() for s in sys.argv[1:3])
repo = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("window", repo / "scripts/reader-ab/window.py")
window = importlib.util.module_from_spec(spec)
spec.loader.exec_module(window)
root.mkdir()
marker = root / "query.py"
marker.write_text("#!/bin/sh\necho unexpected >> query.log\n")
marker.chmod(0o700)


def wait(message, timeout=90):
    window.wait_for(lambda: message in log.read_text(), "missing " + message, timeout)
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
    act("windowfocus", win)
    return win


def close():
    window.close_window(wid)
    assert proc.wait(10) == 0
    assert not (root / "query.log").exists()


def snap(name=None):
    raw = sp.check_output(["xwd", "-silent", "-id", str(wid)], timeout=5)
    header = struct.unpack(">25I", raw[:100])
    assert (header[4], header[5], header[11]) == (1280, 800, 32)
    image = Image.frombytes("RGB", (1280, 800), raw[header[0] + header[19] * 12 :], "raw", "BGRX", header[12])
    if name:
        image.save(root / f"{name}.png")
    return np.asarray(image).astype(int)


def button(pixels):
    # The enabled main button is filled in orange. Ignore warning text.
    r, g, b = pixels[92:740, 876:995].transpose((2, 0, 1))
    orange = (r > g + 50) & (g > b + 20)
    rows = np.flatnonzero(orange.sum(axis=1) > 65)
    if len(rows) < 6:
        return None
    return 92 + int(np.median(rows))


def press(name, delay=0.25):
    window.wait_for(lambda: button(snap()), f"no action for {name}")
    y = button(snap(name))
    click(916, y, delay)


def read(name):
    file = root / name
    window.wait_for(lambda: file.is_file() and file.stat().st_size, f"missing {name}")
    return json.loads(file.read_text())


with zipfile.ZipFile(repo / "site/examples/night.zip") as archive:
    (root / "stars.csv").write_bytes(archive.read("practice/catalogue.csv"))
    with archive.open("practice/night/01.fits") as source, fits.open(source) as hdus:
        image = hdus[0]
        extension = fits.ImageHDU(np.stack([image.data[::-1], image.data]), header=image.header)
        fits.HDUList([fits.PrimaryHDU(), extension]).writeto(root / "cube.fits")
        fits.writeto(root / "pixels.fits", image.data)

digest = window.digest(root / "cube.fits")
options = ("--tiles", "--offline", "--part=1", "--plane=2", "--zoom=4", "--center=106,93")
with window.viewer(root, binary, "cube.fits", "cube", *options) as (proc, log):
    wid = start()
    click(410, 405)
    key("i")
    key("ctrl+s")
    before = read("cube.session.json")
    assert before["target"] and before["offline"] and before["invert"]
    key("g")
    assert "frame ready" not in log.read_text()
    press("field-offer")
    wait("frame ready cube.fits HDU 1 plane 2")
    key("ctrl+s")
    assert before == read("cube.session-1.json")
    assert not (root / "cube.field").exists()
    press("field-loaded")
    wait("Field results in ")
    snap("field-result")
    doc = read("cube.field/field.json")
    assert doc["image"]["sha256"] == digest
    assert (doc["image"]["part"], doc["image"]["plane"]) == (1, 2)
    assert len(doc["detections"]) == 16
    assert not read("cube.field/analysis.json")["online"]
    key("bracketleft")
    wait("frame ready cube.fits HDU 1 plane 1")
    key("g")
    press("other-plane")
    window.wait_for(lambda: log.read_text().count("frame ready cube.fits HDU 1 plane 1") == 2, "lost --tiles")
    close()
assert digest == window.digest(root / "cube.fits")

with window.viewer(root, binary, "pixels.fits", "pixels", "--tiles", "--offline") as (proc, log):
    wid = start()
    key("a")
    click(966, 68)  # Diffuse light
    press("tools-offer")
    wait("frame ready pixels.fits HDU 0 plane 1")
    snap("tools-loaded")
    click(916, 232)
    wait("deep ready")
    key("g")
    snap("unlocated")
    click(932, 220)
    act("type", "--delay", "25", "stars.csv")
    key("Return")
    press("solve")
    wait("Field results in ")
    assert read("pixels.field/field.json")["counts"]["matched"] == 14
    snap("solved")
    click(1042, 66)  # Original
    ready = "frame ready pixels.fits HDU 0 plane 1"
    window.wait_for(lambda: log.read_text().count(ready) == 2, "lost original")
    key("ctrl+s")
    assert read("pixels.session.json")["sha256"] == window.digest(root / "pixels.fits")
    # Keep file identity checks even after solving and restoring the original.
    replacement = root / "replacement.fits"
    replacement.write_bytes((root / "pixels.fits").read_bytes())
    replacement.replace(root / "pixels.fits")
    key("ctrl+s")
    assert not (root / "pixels.session-1.json").exists()
    close()


def sparse(name, width, height):
    header = fits.Header()
    for key, value in (("SIMPLE", True), ("BITPIX", 8), ("NAXIS", 2), ("NAXIS1", width), ("NAXIS2", height)):
        header[key] = value
    with (root / name).open("xb") as file:
        file.write(header.tostring().encode("ascii"))
        file.truncate(2880 + (width * height + 2879) // 2880 * 2880)


# No --tiles. Both frames should switch to region reads automatically.
sparse("large.fits", 8000, 4000)
with window.viewer(root, binary, "large.fits", "large", "--offline", "--zoom=1") as (proc, log):
    wid = start()
    key("g")
    press("large-offer", delay=0.01)
    key("i")  # Keep interacting while the worker is reading.
    snap("large-working")
    wait("frame ready large.fits HDU 0 plane 1")
    key("ctrl+s")
    assert read("large.session.json")["invert"]
    snap("large-loaded")
    close()

sparse("huge.fits", 8001, 8000)
with window.viewer(root, binary, "huge.fits", "huge", "--offline", "--zoom=1") as (proc, log):
    wid = start()
    key("g")
    assert button(snap("above-limit")) is None
    assert "frame ready" not in log.read_text()
    close()
for name in ("large.fits", "huge.fits"):
    (root / name).unlink()
print("OK: explicit full plane, cube, viewport, local Field, Tools, 32 Mpx and 64 Mpx limits")

if sys.argv[3:]:
    # The boundary itself, with a working TAN header and one star per 800 px
    # cell. Stream the fixture in strips. Field can take minutes in debug.
    header = fits.Header()
    for card, value in (
        ("SIMPLE", True), ("BITPIX", 8), ("NAXIS", 2), ("NAXIS1", 8000), ("NAXIS2", 8000),
        ("CTYPE1", "RA---TAN"), ("CTYPE2", "DEC--TAN"), ("CRVAL1", 150.), ("CRVAL2", 2.),
        ("CRPIX1", 4000.), ("CRPIX2", 4000.), ("CDELT1", -0.0003), ("CDELT2", 0.0003),
    ):
        header[card] = value
    rng = np.random.default_rng(1284)
    dy, dx = np.mgrid[-7:8, -7:8]
    star = 120 * np.exp(-(dx * dx + dy * dy) / (2 * 1.6**2))
    wide = root / "wide.fits"
    with wide.open("xb") as file:
        file.write(header.tostring().encode("ascii"))
        for _ in range(10):
            strip = rng.standard_normal((800, 8000), dtype=np.float32) * 3 + 80
            for c in range(400, 8000, 800):
                strip[393:408, c - 7:c + 8] += star
            file.write(strip.round().astype(np.uint8))
        file.truncate(2880 + (8000 * 8000 + 2879) // 2880 * 2880)
    del strip
    digest = window.digest(wide)
    with window.viewer(root, binary, wide.name, "wide", "--offline", "--zoom=1", "--center=3595,3595") as (proc, log):
        wid = start()
        key("g")
        press("wide-offer", delay=0.01)
        key("i")
        snap("wide-working")
        wait("frame ready wide.fits HDU 0 plane 1", timeout=300)
        key("ctrl+s")
        assert read("wide.session.json")["sha256"] == digest
        assert read("wide.session.json")["invert"]
        key("i")
        press("wide-loaded")
        wait("Field results in ", timeout=600)
        snap("wide-result")
        doc = read("wide.field/field.json")
        assert doc["image"]["sha256"] == digest and doc["counts"]["requests"] == 0
        detections = doc["detections"]
        centres = range(401, 8000, 800)
        error = max(
            min(math.hypot(d["x"] - x, d["y"] - y) for d in detections)
            for x in centres for y in centres
        )
        assert error < 0.2
        close()
    assert window.digest(wide) == digest
    wide.unlink()
    print(f"OK: 64 Mpx, {len(detections)} detections, 100 injected stars recovered within {error:.4f} px")
