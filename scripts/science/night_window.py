"""Follow the practice target from an X11 click through two real CLI commands.

Use a dedicated X11 display with xdotool, xwd, NumPy and Astropy. A 1600x1000
Xvfb screen fits the default 1280x800 viewer. Keep this display isolated while
the script supplies pointer and keyboard input. Pass a new output directory.
"""

import importlib.util
import json
import subprocess as sp
import sys
import time
import zipfile
from pathlib import Path

import numpy as np
from astropy.io import fits
from astropy.wcs import WCS

spec = importlib.util.spec_from_file_location(
    "window", Path(__file__).resolve().parents[1] / "reader-ab" / "window.py"
)
window = importlib.util.module_from_spec(spec)
spec.loader.exec_module(window)
if len(sys.argv) != 3:
    raise SystemExit("usage: night_window.py DESKTOP_BINARY NEW_DIRECTORY")
binary, root = (Path(s).resolve() for s in sys.argv[1:])
archive = Path(__file__).resolve().parents[2] / "site" / "examples" / "night.zip"
root.mkdir()
with zipfile.ZipFile(archive) as zipped:
    paths = {f"practice/night/{i:02d}.fits" for i in range(1, 6)} | {
        "practice/README.txt",
        "practice/comparison.csv",
        "practice/catalogue.csv",
    }
    if set(zipped.namelist()) != paths or len(zipped.namelist()) != len(paths):
        raise ValueError("unexpected archive contents")
    zipped.extractall(root)
fields = root / "practice/night"
original = {f: window.digest(f) for f in fields.glob("*.fits")}
assert len(original) == 5


def act(*args):
    sp.run(["xdotool", *map(str, args)], check=True, timeout=4)
    time.sleep(0.25)


def key(k):
    act("key", "--clearmodifiers", k)


def check(path):
    window.wait_for(lambda: path.exists() and path.stat().st_size, "missing " + path.name)
    return json.loads(path.read_text())


def snapshot(wid, name):
    sp.run(["xwd", "-silent", "-id", str(wid), "-out", str(root / (name + ".xwd"))], timeout=5, check=True)


def start(proc, log):
    wid = window.wait_for(lambda: window.window_of(proc), "no window", 30)
    window.wait_for(lambda: "window is ready" in log.read_text(), "no field", 30)
    time.sleep(0.6)
    act("windowfocus", wid)
    return wid


def end(proc, wid):
    window.close_window(wid)
    assert proc.wait(10) == 0


with window.viewer(root, binary, fields, "night", "--offline") as (proc, log):
    wid = start(proc, log)
    # Centre of the 208x208 field in the 1280x800 window at scale 1.
    act("mousemove", "--window", wid, 432, 424)
    act("click", "1")
    key("ctrl+e")
    selection = root / "01.selection.json"
    s = check(selection)
    print("target", s["target_pixel"], s["sky"], flush=True)
    point = [s["target_pixel"][k] for k in ("x", "y")]
    # A click selects the measured centroid, slightly off the injected centre.
    assert np.max(np.abs(np.array(point) - [105, 105])) < 0.38
    world = WCS(fits.getheader(fields / "01.fits")).all_pix2world([point], 1)
    snapshot(wid, "selected")
    for n in range(1, 6):
        stem = f"{n:02d}"
        if n > 1:
            key("Next")
            window.wait_for(
                lambda stem=stem: f"frame ready {stem}.fits HDU 0 plane 1 " in log.read_text(),
                "next exposure",
                20,
            )
        key("ctrl+s")
        rec = check(root / (stem + ".session.json"))
        expected = WCS(fits.getheader(fields / (stem + ".fits"))).all_world2pix(world, 1)[0]
        np.testing.assert_allclose(rec["target"], expected, rtol=0, atol=0.0015)
        print(stem, rec["target"], rec["sky_deg"], flush=True)
        if n == 2:
            key("b")
            window.wait_for(lambda: "WCS blink" in log.read_text(), "blink")
            time.sleep(0.4)
            snapshot(wid, "blink")
            key("b")
    snapshot(wid, "fifth")
    end(proc, wid)
with window.viewer(
    root, binary, fields, "restored", "--offline", "--session", str(root / "05.session.json")
) as (proc, log):
    wid = start(proc, log)
    key("ctrl+e")
    last = check(root / "05.selection.json")
    np.testing.assert_allclose(
        [last["target_pixel"][i] for i in ("x", "y")], rec["target"], atol=0.0015, rtol=0
    )
    end(proc, wid)


def cli(what, *args):
    r = sp.run(
        [binary, what, "night", "--selection", selection, "--json", *args],
        capture_output=True,
        check=False,
        timeout=20,
        cwd=fields.parent,
    )
    if r.returncode not in (0, 2):
        raise ValueError(r.stderr[:250])
    return json.loads(r.stdout)


x = cli("investigate", "--catalogue", "catalogue.csv")
assert x["for_review"] == 1
f = cli("photometry", "--references", "comparison.csv", "--radius", "5")
ratios = [q["relative_flux"] for q in f["points"]]
np.testing.assert_allclose(ratios, [1.015, 1, 1.007, 0.752, 0.754], atol=0.01, rtol=0)
print("selection handed to investigate and photometry", x["for_review"], ratios, flush=True)
assert original == {f: window.digest(f) for f in fields.glob("*.fits")}
print("PASS five WCS positions, blink, session and selection intact, original hashes match")
