"""Offline cross-exposure controls. Run with BIN NEW_DIR from the checkout.
Needs NumPy and Astropy. All inputs are synthetic and come from the practice field.
"""
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import zipfile

from astropy.io import fits
import numpy as np


binary, root = [Path(p).resolve() for p in sys.argv[1:]]
repo = Path(__file__).resolve().parents[1]
root.mkdir()


def run(*args):
    status = subprocess.run([binary, *args], cwd=root, capture_output=True, text=True)
    if status.returncode:
        raise AssertionError((status.returncode, status.stderr[-560:]))


def data(page):
    match = re.search(r'<script type="application/json" id="data">(.*?)</script>', page.read_text(), re.S)
    return json.loads(match[1])


with zipfile.ZipFile(repo / "site/examples/field.zip") as z:
    for name in ("target.fits", "atlas.csv", "blue.csv", "infrared.csv"):
        (root / name).write_bytes(z.read("field/" + name))

# Declare a synthetic calibration before fitting. Regenerate the plate and
# catalogue bindings using the actual CLI, including file identity checks.
with fits.open(root / "target.fits") as hdus:
    hdus[0].header.update(MAGZP=30., MAGSYS="AB", INSTRUME="Simulated camera")
    hdus.writeto(root / "input.fits")
run("solve", "input.fits", "--catalogue", "atlas.csv", "--offline", "--output", "solved.fits", "--report", "solution.json")
run("field", "solved.fits", "--solution", "solution.json", "--offline", "--catalogue", "atlas.csv",
    "--catalogue", "infrared.csv", "--catalogue", "blue.csv", "--report", "field.json")
field = json.loads((root / "field.json").read_text())
assert field["discover"]["review_ids"] == [23, 72, 47, 149, 21]
ref = root / "references"
subprocess.run([sys.executable, repo / "scripts/check-counterparts.py", binary, root / "solved.fits",
                root / "field.json", ref], cwd=root, check=True)
first = data(ref / "ABRIR.html")
assert first["primary_photometry"]["calibration"]["system"] == "AB"
a, b = [v["checks"] for v in first["overlays"]]
ids = {m["field_id"]: i for i, m in enumerate(first["marks"]) if m.get("measured")}
idx = ids[23]
for k, expected in {23: "Mixed", 72: "Mixed", 149: "Check change", 47: "Repeat", 21: "Repeat"}.items():
    assert first["evidence"][ids[k]]["label"] == expected, (k, first["evidence"][ids[k]])
for i in range(len(first["marks"])):
    if i not in ids.values():
        assert a["grades"][i] is b["grades"][i] is first["primary_photometry"]["rows"][i] is None
assert a["rows"][ids[47]]["photometry"] is None
assert b["rows"][ids[21]]["photometry"] is None
quiet = b["rows"][idx]["photometry"]
assert quiet["flux"] < 0 and quiet["magnitude"] is None and abs(quiet["snr"]) < 3
assert quiet["control_count"] >= 12
assert abs(quiet["limit_5sigma"] - 5 * max(quiet["background_error"], quiet["control_sigma"])) < 1e-8
assert abs(quiet["mag_limit_5sigma"] - (30 - 2.5 * np.log10(quiet["limit_5sigma"]))) < 1e-8
# Independent, finely sampled aperture on the original FITS. Use Astrocrab's
# reported primary centroid, not the peak on the second night.
mark = first["marks"][idx]["position"]
y, x = np.indices((19, 19)) + 1
xs, ys = int(mark["x"]) - 9, int(mark["y"]) - 9
x, y = x + xs - mark["x"], y + ys - mark["y"]
ap = np.zeros_like(x)
for dx in (np.arange(64) + .5) / 64 - .5:
    for dy in (np.arange(64) + .5) / 64 - .5:
        ap += ((x + dx)**2 + (y + dy)**2 <= 9) / 4096
img = fits.getdata(ref / "Night-2.fits")[ys:ys+19, xs:xs+19].astype(float)
sky = np.nanmedian(img[(x*x+y*y >= 25) & (x*x+y*y <= 81)])
independent = ((img - sky)*ap).sum()
assert abs(independent - quiet["flux"]) < .2 * quiet["error"], (independent, quiet)
base = ["view", "solved.fits", "--field-report", "field.json", "--offline", "--no-open"]
layers = ["--overlay", "references/Night-1.fits", "--overlay", "references/Night-2.fits"]
for threads in (1, 4):
    name = f"threads-{threads}.html"
    run(*base, *layers, "--threads", str(threads), "--bin", "2", "-o", name)
    other = data(root / name)
    assert other["primary_photometry"] == first["primary_photometry"]
    assert other["evidence"] == first["evidence"]
    for l, r in zip(first["overlays"], other["overlays"], strict=True):
        assert l["checks"] == r["checks"]
    (root / name).unlink()

before = {p: hashlib.sha256(p.read_bytes()).digest() for p in root.rglob("*.fits")}
# Use separate checks for each edited header so that identical-pixel
# protection cannot hide a failure in the band, timing or calibration test.
cases = [
    ({"MAGZP": 21.}, "Shallow"),
    ({"FILTER": "R"}, "Inconclusive"),
    ({"MAGSYS": "Vega"}, "Inconclusive"),
    ({"MAGZP": None}, "Inconclusive"),
    ({"BUNIT": "MJy/sr"}, "Inconclusive"),
    ({"DATE-OBS": "2026-01-05T05:10:15"}, "Excluded"),
    ({"NCOMBINE": 2}, "Excluded"),
    ({"MAGZERO": 24.}, "Inconclusive"),
    ({"BUNIT": "nanomaggies", "MAGZP": None}, "Shallow"),
    ({"CRPIX1": 514.25}, "Inconclusive"),
    ({"BUNIT": "nanomaggies"}, "Inconclusive"),
    ({"BUNIT": "nanomaggies", "MAGZP": None, "MAGSYS": "Vega"}, "Inconclusive"),
    ({"MAGSYS": "ab"}, "Check change"),
    ({"MAGTYPE": "ST"}, "Inconclusive"),
]
for j, (changes, expected) in enumerate(cases):
    with fits.open(ref / "Night-2.fits") as h:
        for key, value in changes.items():
            if value is None:
                del h[0].header[key]
            else:
                h[0].header[key] = value
        h.writeto(root / "control.fits")
    run(*base, "--overlay", "control.fits", "-o", "control.html")
    c = data(root / "control.html")["overlays"][0]["checks"]
    assert c["grades"][idx]["label"] == expected, (changes, c["grades"][idx], c["geometry"])
    if j in (3, 4, 7, 10, 11, 13):
        assert c["rows"][idx]["photometry"]["mag_limit_5sigma"] is None
    if j == 8:
        assert c["calibration"]["zero_point"] == 22.5
    (root / "control.html").unlink()
    (root / "control.fits").unlink()
run(*base, *layers, "--overlay", "references/Night-2.fits", "--overlay", "solved.fits", "-o", "copies.html")
copies = data(root / "copies.html")
assert copies["evidence"][idx]["counts"]["excluded"] == 2
assert copies["evidence"][idx]["counts"]["contrast"] == 1
assert all(v["checks"]["grades"][idx]["label"] == "Excluded" for v in copies["overlays"][2:])
(root / "copies.html").unlink()
# Reuses of a B exposure do not provide independent temporal support.
for mode in ("overlap", "rescale", "neighbour", "poor_local_wcs", "broad", "weak"):
    with fits.open(ref / "Night-2.fits") as h:
        z = h[0].data
        if mode == "overlap":
            h[0].header["DATE-OBS"] = "2026-01-01T03:21:30"
        elif mode == "rescale":
            h[0].header["DATE-OBS"] = "2026-01-04T03:21:30"
            z[:] = 2*z+1
        elif mode == "poor_local_wcs":
            # A local registration error leaves the rest of the field well aligned.
            z[:280] = np.roll(z[:280], 14, axis=1)
        elif mode == "broad":
            # Broaden the stellar profiles without changing the quiet aperture.
            rng = np.random.default_rng(42)
            z[:] = rng.normal(1000, 4, z.shape)
            for q in field["detections"]:
                if q["id"] in (23, 149):
                    continue
                xx, yy = int(q["x"]), int(q["y"])
                patch = np.s_[max(0, yy-16):yy+16, max(0, xx-16):xx+16]
                j, i = np.indices(z[patch].shape)
                z[patch] += 600*np.exp(-((i+max(0, xx-16)+1-q["x"])**2+(j+max(0, yy-16)+1-q["y"])**2)/8.6)
        else:
            if mode == "weak":
                h[0].header["DATE-OBS"] = "2026-01-04T03:21:30"
                z[:] = np.random.default_rng(14).normal(1000, 4, z.shape)
                with fits.open(ref / "Night-1.fits") as night:
                    z[:] += np.maximum(night[0].data-1016, 0)
                z[ys:ys+19, xs:xs+19] = img + 10*np.exp(-(x*x+y*y)/5.5)
            else:
                z[ys:ys+19, xs:xs+19] += 600*np.exp(-((x-5)**2+y*y)/5.5)
        h.writeto(root / "variant.fits")
    prior = layers[:2] if mode == "overlap" else layers[2:] if mode in ("rescale", "weak") else []
    run(*base, *prior, "--overlay", "variant.fits", "-o", "variant.html")
    page = data(root / "variant.html")
    item = page["overlays"][-1]["checks"]
    g, row = item["grades"][idx], item["rows"][idx]
    if mode in ("overlap", "rescale"):
        assert g == {"label": "Excluded", "reason": "Related layer"}, (mode, g)
    elif mode == "neighbour":
        p = row["photometry"]
        assert "nearby_source" in p["flags"] and p["flux"] is not None
        assert all(p[k] is None for k in ("limit_5sigma", "mag_limit_5sigma", "magnitude", "mag_error"))
    elif mode == "poor_local_wcs":
        assert item["geometry"]["pairs"] > 80 and g["reason"] == "Local alignment unverified", (g, row)
    elif mode == "broad":
        assert "PSFs" in g["reason"], (g, item["geometry"], row)
    else:
        assert g["label"] == "Inconclusive" and page["evidence"][idx]["label"] == "Mixed", (g, row)
    print(mode, g)
    (root / "variant.fits").unlink()
    (root / "variant.html").unlink()
assert all(hashlib.sha256(p.read_bytes()).digest() == h for p, h in before.items())
print(f"PASS. {len(cases)} controls, duplicate rejection, 1 vs 4 threads, bin 2, immutable FITS. "
      f"Fixed position flux {quiet['flux']:.3f} vs {independent:.3f} ADU, 5 sigma {quiet['mag_limit_5sigma']:.3f} mag.")
