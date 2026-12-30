"""Measure region reads on a synthetic 100 Mpx FITS in a private Linux X11 display.

Needs a release desktop build, xdotool, NumPy, Astropy and Pillow with XCB.
The viewer runs offline. No outside files are opened and the fixture is removed.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

import numpy as np
from astropy.io import fits
from astropy.wcs import WCS
from PIL import ImageGrab


def generate(path):
    header = fits.Header()
    for key, value in {
        "SIMPLE": True, "BITPIX": -32, "NAXIS": 2, "NAXIS1": 10000, "NAXIS2": 10000,
        "CTYPE1": "RA---TAN", "CTYPE2": "DEC--TAN", "CRVAL1": 359.975, "CRVAL2": 28.0,
        "CRPIX1": 5000.5, "CRPIX2": 5000.5, "CD1_1": -0.000207, "CD1_2": 0.000078,
        "CD2_1": 0.000078, "CD2_2": 0.000207,
    }.items():
        header[key] = value
    with path.open("xb") as f:
        f.write(header.tostring().encode("ascii"))
        x = np.arange(10000, dtype=np.int32)[None, :]
        for j in range(0, 10000, 50):
            y = np.arange(j, j + 50, dtype=np.int32)[:, None]
            data = 24 + (x * 37 + y * 11 + x * y % 211) % 207 + 0.25
            f.write(data.astype(">f4").tobytes())
        f.write(bytes(-f.tell() % 2880))


def generate_packed(path):
    data = np.random.default_rng(772).integers(-32768, 32768, (4096, 8192), dtype=np.int16)
    image = fits.CompImageHDU(data, compression_type="RICE_1", tile_shape=(256, 256))
    fits.HDUList([fits.PrimaryHDU(), image]).writeto(path)
    crop = data[2047+256:2047-256:-1, 4096-256:4096+256].astype(float)
    return (crop + 32768) * 255 / 65535


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def xdo(*args):
    return subprocess.run(["xdotool", *map(str, args)], check=True, capture_output=True,
                          timeout=5, text=True).stdout.strip()


def stats(values):
    return {"n": len(values), "median_ms": round(float(np.median(values)), 2),
            "p95_ms": round(float(np.percentile(values, 95)), 2)}


def open_probe(args, work, path, check_frame=False, auto=False, packed=None):
    """Test a default fit and bound logical I/O when opening directly at 1:1."""
    log = work / "centre.log"
    started = time.perf_counter()
    cmd = [args.binary, "view", path.name, "--window", "--offline", "--threads", "1", "--verbose"]
    if packed is not None:
        cmd.extend(["--part", "1", "--center", "4096.5,2048.5", "--limits=-32768,32767"])
    elif not auto:
        cmd.extend(["--center", "6250,7500", "--limits", "0,255"])
    with log.open("w") as stream:
        viewer = subprocess.Popen(cmd, cwd=work, stderr=stream, env=dict(os.environ, LP_NUM_THREADS="1"))
    try:
        while "region view ready:" not in log.read_text():
            if viewer.poll() is not None or time.perf_counter() - started > 90:
                raise RuntimeError(log.read_text())
            time.sleep(.003)
        elapsed = (time.perf_counter() - started) * 1000
        if auto:
            return {"ready_ms": round(elapsed, 2)}
        read = int(re.search(r"rchar:\s+(\d+)", Path(f"/proc/{viewer.pid}/io").read_text())[1])
        limit = path.stat().st_size if packed is not None else path.stat().st_size / 2
        if "at step 1 " not in log.read_text() or read > limit:
            raise RuntimeError(f"Expected a local 1:1 view, read {read} bytes\n{log.read_text()}")
        status = Path(f"/proc/{viewer.pid}/status").read_text()
        result = {"ready_ms": round(elapsed, 2), "logical_reads_mib": round(read / 2**20, 2),
                  "peak_rss_mib": round(int(re.search(r"VmHWM:\s+(\d+)", status)[1]) / 1024, 2)}
        if check_frame:
            time.sleep(.15)
            window = xdo("search", "--sync", "--onlyvisible", "--name", "Astrocrab View - large.fits").splitlines()[-1]
            geom = dict(line.split("=") for line in xdo("getwindowgeometry", "--shell", window).splitlines())
            left, top = int(geom["X"]), int(geom["Y"])
            frame = ImageGrab.grab(bbox=(left, top, left + 1280, top + 800), xdisplay=os.environ["DISPLAY"])
            if args.screenshots:
                frame.save(args.screenshots / "centre.png")
            if packed is not None:
                expected = packed
            else:
                with fits.open(path, memmap=True) as hdus:
                    expected = hdus[0].data[7499+256:7499-256:-1, 6249-256:6249+256]
            diff = np.abs(np.asarray(frame)[170:682, 174:686, 0].astype(int) - np.rint(expected))
            result["max_display_error"] = float(diff.max())
            assert diff.max() <= 1, (diff.max(), diff.mean())
        return result
    finally:
        if viewer.poll() is None:
            viewer.terminate()
            viewer.wait(timeout=10)


def run(args, work, path):
    clock = time.perf_counter
    log = work / "view.log"
    started = clock()
    cmd = [args.binary, "view", path.name, "--window", "--offline", "--threads", "1",
           "--verbose", "--limits", "0,255"]
    with log.open("w") as stream:
        viewer = subprocess.Popen(cmd, cwd=work, stderr=stream, env=dict(os.environ, LP_NUM_THREADS="1"))
    result = {}

    def wait_for(check, seconds=15):
        until = clock() + seconds
        while clock() < until and viewer.poll() is None:
            if check():
                return
            time.sleep(.003)
        raise RuntimeError(f"window failed or timed out\n{log.read_text()}")

    def ready():
        return log.read_text().count("region view ready:")

    def update(*actions):
        before = ready()
        start = clock()
        xdo(*actions)
        wait_for(lambda: ready() > before)
        return (clock() - start) * 1000

    def capture(name):
        shot = ImageGrab.grab(bbox=(left, top, left + width, top + height), xdisplay=os.environ["DISPLAY"])
        if args.screenshots:
            shot.save(args.screenshots / f"{name}.png")
        return np.asarray(shot)

    try:
        wait_for(lambda: "window is ready" in log.read_text())
        result["interactive_ms"] = round((clock() - started) * 1000, 2)
        window = xdo("search", "--sync", "--onlyvisible", "--name", "Astrocrab View - large.fits").splitlines()[-1]
        geom = dict(line.split("=") for line in xdo("getwindowgeometry", "--shell", window).splitlines())
        left, top, width, height = (int(geom[k]) for k in ("X", "Y", "WIDTH", "HEIGHT"))
        if (width, height) != (1280, 800):
            raise RuntimeError(f"Expected a 1280 × 800 window at scale 1, got {geom}")
        xdo("windowfocus", window)
        capture("preview")
        wait_for(ready, 90)
        result["fit_ready_ms"] = round((clock() - started) * 1000, 2)
        time.sleep(.08)
        capture("fit")
        result["native_ms"] = round(update("key", "--delay", "1", "1"), 2)
        time.sleep(.08)
        native = capture("native")
        xdo("mousemove", "--window", window, 315, 323, "click", "1")
        time.sleep(.08)
        capture("pixel")
        xdo("key", "ctrl+e")
        selection = work / "large.selection.json"
        wait_for(lambda: selection.exists() and selection.stat().st_size)
        doc = json.loads(selection.read_text())
        x, y = (doc["clicked"][k] for k in ("x", "y"))
        i, j = (doc["pixel"][k] for k in ("x", "y"))
        assert (i, j) == (int(x + .5), int(y + .5))
        with fits.open(path, memmap=True) as hdus:
            data = hdus[0].data
            ra, dec = WCS(hdus[0].header).all_pix2world([[x, y]], 1)[0]
            assert abs(ra - doc["sky"]["ra"]) < 1e-8 and abs(dec - doc["sky"]["dec"]) < 1e-8
            assert float(data[j - 1, i - 1]) == doc["pixel"]["value"]
            # Compare unmarked screen pixels across several detector tile boundaries.
            block = native[120:730, 60:810, 0].astype(int)
            col = int(x + 60 - 315)
            row = int(y - 120 + 323)
            expected = data[row - 1:row - 1 - len(block):-1, col - 1:col - 1 + block.shape[1]]
            err = np.abs(block - np.rint(expected))
            result["max_display_error"] = float(err.max())
            assert err.max() <= 1, (x, y, err.max(), err.mean(), native[323, 315], data[j-1,i-1])
        assert abs(float(native[323, 315, 0]) - doc["pixel"]["value"]) < 1
        result["pixel"] = doc["pixel"]
        result["sky"] = doc["sky"]
        xdo("key", "r")
        time.sleep(.12)
        xdo("mousemove", "--window", window, 950, 427, "click", "1")
        aperture = work / "large.aperture.json"
        wait_for(lambda: aperture.exists() and aperture.stat().st_size)
        measured = json.loads(aperture.read_text())["aperture"]
        # The synthetic background has no outliers in this annulus.
        yy, xx = np.mgrid[-13:14, -13:14]
        r2 = xx * xx + yy * yy
        with fits.open(path, memmap=True) as hdus:
            area = hdus[0].data[j-14:j+13, i-14:i+13].astype(float)
        sky = np.median(area[(r2 >= 8**2) & (r2 <= 13**2)])
        sub = (np.arange(8) + .5) / 8 - .5
        weights = np.mean([(xx + u)**2 + (yy + v)**2 <= 5**2 for u in sub for v in sub], axis=0)
        flux = np.sum(weights * (area - sky))
        result["aperture_error"] = float(abs(measured["flux"] - flux))
        assert result["aperture_error"] < 1e-8
        capture("measure")
        xdo("mousemove", "--window", window, 905, 72, "click", "1")
        xdo("key", "Escape")
        pan = []
        invert = []
        for n in range(args.samples):
            direction = 1 if n % 16 < 8 else -1
            xdo("mousemove", "--window", window, 430, 426, "mousedown", "1")
            time.sleep(.025)
            pan.append(update("mousemove_relative", "--", 300 * direction, 0))
            xdo("mouseup", "1")
            time.sleep(.025)
            invert.append(update("key", "--delay", "1", "i"))
            time.sleep(.025)
        result["pan"] = stats(pan)
        result["invert"] = stats(invert)
        time.sleep(.10)
        panned = capture("pan")
        xdo("key", "ctrl+s")
        session = work / "large.session.json"
        wait_for(lambda: session.exists() and session.stat().st_size)
        saved = json.loads(session.read_text())
        dx = sum(-300 if n % 16 < 8 else 300 for n in range(args.samples))
        assert saved["viewport"] == {"cx": 5000.5 + dx, "cy": 5000.5, "zoom": 1.0}
        with fits.open(path, memmap=True) as hdus:
            data = hdus[0].data
            expected = data[row - 1:row - 1 - len(block):-1, col - 1 + dx:col - 1 + dx + block.shape[1]]
            if args.samples % 2:
                expected = 255 - expected
            err = np.abs(panned[120:730, 60:810, 0].astype(int) - np.rint(expected))
            result["max_pan_error"] = float(err.max())
            assert err.max() <= 1, (err.max(), err.mean())

        xdo("mousemove", "--window", window, 1043, 72, "click", "1")
        time.sleep(.08)
        update("mousemove", "--window", window, 955, 298, "click", "1")  # Display > ZScale
        contrast = []
        for n in range(args.samples):
            xdo("mousemove", "--window", window, 960 if n % 2 == 0 else 905, 330)
            contrast.append(update("mousedown", "1"))
            xdo("mouseup", "1")
            time.sleep(.025)
        result["contrast"] = stats(contrast)
        result["interactions_ms"] = {
            label: [round(t, 4) for t in values]
            for label, values in (("contrast", contrast), ("invert", invert), ("pan", pan))
        }
        time.sleep(.10)
        contrast_image = capture("contrast")
        assert not np.array_equal(contrast_image[120:730, 60:810], panned[120:730, 60:810])
        # Ensure changing the view mid-scan discards obsolete tile uploads.
        xdo("key", "--delay", "1", "f")
        time.sleep(.08)
        update("key", "--delay", "1", "1")
        time.sleep(.10)
        restored = capture("restored")
        assert "at step 1 " in log.read_text().split("region view ready:")[-1]
        assert np.std(restored[120:730, 60:810, 0]) > 25

        status = Path(f"/proc/{viewer.pid}/status").read_text()
        result["peak_rss_mib"] = round(int(re.search(r"VmHWM:\s+(\d+)", status)[1]) / 1024, 2)
        assert doc["sha256"] == digest(path)
        assert "at step 1 " in log.read_text()
        if args.screenshots:
            (args.screenshots / "view.log").write_text(log.read_text())
            for record in (aperture, session, selection):
                (args.screenshots / record.name).write_bytes(record.read_bytes())
        return result
    finally:
        if viewer.poll() is None:
            viewer.terminate()
            viewer.wait(timeout=10)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--samples", type=int, default=30)
    parser.add_argument("--open-samples", type=int, default=5)
    parser.add_argument("--screenshots", type=Path)
    parser.add_argument("--compressed", action="store_true",
                        help="run only the 1:1 probe on an 8192 × 4096 RICE_1 image")
    args = parser.parse_args()
    if min(args.samples, args.open_samples) < 1:
        parser.error("sample counts must be positive")
    args.binary = args.binary.resolve(strict=True)
    if args.screenshots:
        args.screenshots.mkdir(parents=True, exist_ok=True)
    root = Path(os.environ.get("TMPDIR", str(Path.home() / ".cache")))
    root.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=root) as work:
        path = Path(work) / "large.fits"
        packed = None
        if args.compressed:
            packed = generate_packed(path)
            result = {"compressed_mib": round(path.stat().st_size / 2**20, 2)}
        else:
            generate(path)
            result = run(args, Path(work), path)
            result["auto_fit_ready_ms"] = open_probe(args, Path(work), path, auto=True)["ready_ms"]
        before = os.getloadavg()[0]
        runs = [open_probe(args, Path(work), path, check_frame=(n == 0 or args.compressed), packed=packed)
                for n in range(args.open_samples)]
        result["startup_runs"] = runs
        result["load_1min_during_startups"] = [round(before, 2), round(os.getloadavg()[0], 2)]
        result["available_cpus"] = sorted(os.sched_getaffinity(0))
        result["sha256_binary"] = digest(args.binary)
        result["max_open_rss_mib"] = max(r["peak_rss_mib"] for r in runs)
        result["max_open_display_error"] = max(r.get("max_display_error", 0) for r in runs)
        result["open_at_native_scale"] = stats([r["ready_ms"] for r in runs])
        result["max_open_logical_reads_mib"] = max(r["logical_reads_mib"] for r in runs)
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
