"""Runnable example: python example.py SKY.fits OUTDIR  (needs astrocrab on PATH or ASTROCRAB; astropy optional)."""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from astrocrab import Astrocrab, read_ecsv, read_votable  # noqa: E402

image, outdir = sys.argv[1], sys.argv[2]
a = Astrocrab(os.environ.get("ASTROCRAB", "astrocrab"))
paths = a.annotate_tables(image, outdir)
print("written:", *sorted(paths.values()), sep="\n  ")
try:
    t = read_votable(paths["votable"])
    e = read_ecsv(paths["ecsv"])
    print(f"VOTable {len(t)} rows, columns with units: {[c for c in t.colnames if t[c].unit][:6]}")
    print(f"ECSV    {len(e)} rows, same RA as the VOTable: {abs(t['ra'][0] - e['ra'][0]) < 1e-9}")
except ImportError:
    print("astropy is not installed: tables written, not read back")
r = a.identify(image, pixel=(50, 35), offline=True)
print("identify exit", r.code, "partial" if r.partial else "complete", "verdict:", r.data["analysis"]["verdict"])
