"""Generate two independent synthetic reference frames from the positions in a
saved field report. Usage: check-counterparts.py BIN Simulacion.fits Simulacion.json NEW_DIR
Uses the 0.7.8 Discover exercise. No survey or catalogue requests.
"""
import json
import re
import subprocess
import sys
from pathlib import Path
from astropy.io import fits
import numpy as np

binary, primary, report, out = (Path(s).resolve() for s in sys.argv[1:])
out.mkdir()
rng = np.random.default_rng(42)
data = json.loads(report.read_text())
im, header = fits.getdata(primary, header=True)
yy, xx = np.indices(im.shape) + 1
by_id = {q["id"]: q for q in data["detections"]}
command = [binary, "view", primary, "--field-report", report, "--offline", "--no-open"]
for night, remove, masked in [(1, [72, 149], 47), (2, [23, 149], 21)]:
    header["DATE-OBS"] = f"2026-01-0{night}T03:21:12"
    header["OBJECT"] = "Simulation, independent synthetic noise"
    field = rng.normal(1000, 4, im.shape)
    for k, q in by_id.items():
        if k not in remove:
            x, y = q["x"], q["y"]
            box = np.s_[max(int(y)-13, 0):int(y)+12, max(int(x)-13, 0):int(x)+12]
            field[box] += 600*np.exp(-((xx[box]-x)**2+(yy[box]-y)**2)/5.5)
    q = by_id[masked]
    field[(xx-q["x"])**2+(yy-q["y"])**2 < 22**2] = np.nan
    path = out / f"Night-{night}.fits"
    fits.writeto(path, field.astype("f4"), header)
    command += ["--overlay", path]
page = out / "ABRIR.html"
subprocess.run(command + ["-o", page], check=True)
model = json.loads(re.search(r'<script type="application/json" id="data">(.*?)</script>', page.read_text(), re.S)[1])
for layer, missing, masked in zip(model["overlays"], [{72,149}, {23,149}], [47,21], strict=True):
    checks = layer["checks"]
    assert checks["relation"] == "Different timestamps"
    for i, (m, row) in enumerate(zip(model["marks"], checks["rows"], strict=True)):
        if not m.get("measured"):
            assert row is None
            continue
        k = m["field_id"]
        expected = "No coverage" if k == masked else "No detection" if k in missing else "Nearby detection"
        assert row["state"] == expected, (k, row)
        assert str(i) in checks["charts"]
        if expected == "Nearby detection":
            assert row["snr"] >= 5 and row["offset_arcsec"] < 1
        else:
            assert row["snr"] is None
    print(layer["label"], len(by_id), "positions verified")
