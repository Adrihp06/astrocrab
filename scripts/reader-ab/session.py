"""Verify the native two-frame viewer on a private 1600x1000 Xvfb screen.

python3 -I scripts/reader-ab/session.py DESKTOP NEW_DIR
Requires Astropy, NumPy, xdotool and xwd. No remote catalogue is used.
The three small files represent the same exposure, not separate epochs.
"""
import csv
import importlib.util
import json
from pathlib import Path
import subprocess as sp
import sys
import time

from astropy.io import fits
from astropy.wcs import WCS
import numpy as np

spec = importlib.util.spec_from_file_location("window", Path(__file__).with_name("window.py"))
window = importlib.util.module_from_spec(spec)
spec.loader.exec_module(window)
binary = Path(sys.argv[1]).resolve()
root = Path(sys.argv[2]).resolve()
root.mkdir()
folder = root / "frames"
folder.mkdir()
base = Path(__file__).resolve().parents[2] / "site" / "sky.fits"
(folder / "a.fits").write_bytes(base.read_bytes())
img = fits.getdata(base)
header = fits.getheader(base)
shift = header.copy()
shift["CRPIX1"] += 7
shift["CRPIX2"] -= 2
fits.writeto(folder / "b.fits", np.roll(img, (-2, 7), (0, 1)), shift)
rot = header.copy()
rot["CRPIX1"], rot["CRPIX2"] = header["CRPIX2"], 257 - header["CRPIX1"]
for j in [1, 2]:
    rot[f"CD{j}_1"], rot[f"CD{j}_2"] = header[f"CD{j}_2"], -header[f"CD{j}_1"]
fits.writeto(folder / "c.fits", np.rot90(img), rot)
cube = fits.ImageHDU(np.stack([img, img * 3]), header)
fits.HDUList([fits.PrimaryHDU(), cube]).writeto(folder / "d.fits")
(folder / "notes.txt").write_text("Ignored")
hashes = {p: window.digest(p) for p in folder.iterdir()}
(root / "query.py").write_text("#!/bin/sh\ntouch queried\nexit 1\n")
(root / "query.py").chmod(0o755)


def start(proc, log):
    wid = window.wait_for(lambda: window.window_of(proc), "no window", 30)
    window.wait_for(lambda: "window is ready" in log.read_text(), "no field", 30)
    time.sleep(.45)
    act("windowfocus", wid)
    return wid


def act(*args):
    sp.run(["xdotool", *map(str, args)], check=True, timeout=4)
    time.sleep(.2)


def key(k):
    act("key", "--clearmodifiers", k)


def click(x, y):
    act("mousemove", "--window", wid, x, y)
    act("click", "1")


def save(name):
    key("ctrl+s")
    dest = root / (name + ".json")
    window.wait_for(lambda: dest.exists() and dest.stat().st_size, name)
    return json.loads(dest.read_text())


def next_frame(name, plane=1, key_name="Next", part=0):
    key(key_name)
    window.wait_for(lambda: f"frame ready {name}.fits HDU {part} plane {plane} " in log.read_text(), name, 12)


def end():
    window.close_window(wid)
    assert proc.wait(10) == 0


with window.viewer(root, binary, folder, "folder", "--offline") as (proc, log):
    wid = start(proc, log)
    key("slash")
    act("type", "--delay", "60", "d6")
    click(945, 142)
    act("mousemove", "--window", wid, 430, 426)
    act("click", "--repeat", 3, 4)
    act("mousedown", 1)
    act("mousemove", "--window", wid, 493, 461)
    act("mouseup", 1)
    key("r")
    window.shot(root, wid, "aperture")
    key("ctrl+e")
    selection = root / "a.selection.json"
    window.wait_for(lambda: selection.exists() and selection.stat().st_size, "no selection")
    doc = json.loads(selection.read_text())
    assert doc["target_pixel"] == {"x": 50.263, "y": 34.66}
    assert doc["plane"] == 1 and doc["part"] == 0
    a = save("a.session")
    assert a["target"] == [50.263, 34.66] and a["viewport"]["zoom"] > 4
    reference = WCS(header).all_pix2world([a["target"]], 1)
    assert np.allclose(reference, a["sky_deg"], atol=1e-8, rtol=0)
    for name in ["b", "c"]:
        next_frame(name)
        s = save(name + ".session")
        expected = WCS(fits.getheader(folder / (name + ".fits"))).all_world2pix(reference, 1)[0]
        assert np.allclose(s["target"], expected, atol=.001, rtol=0)
        assert np.allclose(s["ruler"], expected, atol=.001, rtol=0)
        key("b")
        window.wait_for(lambda: log.read_text().count("WCS blink") >= (1 if name == "b" else 2), "not blinking")
        window.shot(root, wid, name + "-blink")
        key("b")
        key("q")
    key("t")
    window.shot(root, wid, "table")
    click(1086, 70)
    window.shot(root, wid, "display")
    click(903, 70)
    for y, dest in [(153, "c.selection.reg"), (185, "c.siril.csv"), (218, "c.cutout.png")]:
        click(1172, 24)
        click(1120, y)
        window.wait_for(lambda: (root / dest).is_file(), dest)
    assert "circle(34.66000,206.73700," in (root / "c.selection.reg").read_text()
    with (root / "c.siril.csv").open() as f:
        csv_rows = list(csv.DictReader(f))
    assert len(csv_rows) == 1
    assert np.allclose([float(csv_rows[0][k]) for k in ["ra", "dec"]], reference, atol=1e-8, rtol=0)
    assert (root / "c.cutout.png").read_bytes()[:8] == b"\x89PNG\r\n\x1a\n"
    next_frame("d", part=1)
    next_frame("d", 2, "bracketright", part=1)
    cube_session = save("d.session")
    assert cube_session["plane"] == 2 and cube_session["part"] == 1
    end()

with window.viewer(root, binary, folder, "resume", "--session", str(root / "c.session.json")) as (proc, log):
    wid = start(proc, log)
    key("q")
    restored = save("c.session-1")
    assert np.allclose(restored["target"], s["target"], atol=1e-9, rtol=0)
    assert np.allclose(list(restored["viewport"].values()), list(s["viewport"].values()), atol=1e-9, rtol=0)
    assert restored["offline"]
    end()

for key_name, bad_value in [("sha256", "0" * 64), ("sky_deg", [1., 1.]), ("file", "../a.fits")]:
    p = root / (key_name + "-bad.json")
    p.write_text(json.dumps({**s, key_name: bad_value}))
    cmd = [binary, "view", folder, "--window", "--session", p]
    failed = sp.run(cmd, capture_output=True, timeout=15)
    assert failed.returncode == 1 and b"session" in failed.stderr.lower() or (
        failed.returncode == 1 and b"saved file" in failed.stderr)
assert all(window.digest(p) == h for p, h in hashes.items())
assert not (root / "queried").exists()
print("Three WCS orientations, HDU and cube, ruler, pan, zoom, blink, session round trip, three refusals, three exports and integrity OK")
