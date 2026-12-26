#!/usr/bin/env python3
"""Gnuastro both ways, with the real programs (application test, not a format test).

  1. `astrocrab annotate --gnuastro` -> asttable reads it (32 columns, 72 rows), filters it (snr > 20) and writes text and FITS.
  2. Those files -> `astrocrab batch` reads them (offline: inside `unshare -rn`, no network) and gives back the same rows,
     names and positions.

usage: interchange_gnuastro.py WORKDIR [IMAGE]        WORKDIR outside the repository, e.g. ~/.cache/astrocrab-work/stage-6/gn2
Needs the Gnuastro root of ~/.cache/astrocrab-work/stage-2/gnuastro/root (extracted Debian package) and
CARGO_TARGET_DIR or ASTROCRAB. No arguments go through a shell.
"""
import json
import os
import subprocess
import sys
from pathlib import Path
WORKBASE = Path(os.environ.get("ASTROCRAB_WORK", Path.home() / ".cache/astrocrab-work"))

work = os.path.abspath(sys.argv[1])
image = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else os.path.join(os.path.dirname(__file__), "..", "site", "sky.fits")
root = str(WORKBASE / "stage-2/gnuastro/root/usr")
astrocrab = os.environ.get("ASTROCRAB") or os.path.join(os.environ.get("CARGO_TARGET_DIR", "target"), "release", "astrocrab")
env = dict(os.environ, LD_LIBRARY_PATH=root + "/lib/x86_64-linux-gnu")
for bad in ("/tmp", "/dev/shm"):
    assert not work.startswith(bad), "work outside /tmp and /dev/shm"
os.makedirs(work + "/.gnuastro", exist_ok=True)
# asttable wants its configuration in the working directory
for f in os.listdir(str(WORKBASE / "stage-6/gn/.gnuastro")):
    src = str(WORKBASE / "stage-6/gn/.gnuastro/") + f
    if not os.path.exists(work + "/.gnuastro/" + f):
        open(work + "/.gnuastro/" + f, "wb").write(open(src, "rb").read())

checks = []


def check(name, ok, detail=""):
    checks.append(ok)
    print(("ok   " if ok else "FAIL ") + name + (f"  {detail}" if detail and (not ok or len(detail) < 60) else ""))


def run(cmd, **kw):
    return subprocess.run(cmd, cwd=work, env=env, capture_output=True, text=True, shell=False, **kw)


txt = work + "/marks.txt"
r = run([astrocrab, "annotate", image, "--offline", "--gnuastro", txt, "--csv", work + "/marks.full.csv"])
check("annotate wrote the Gnuastro text", r.returncode == 0 and os.path.exists(txt), r.stderr[:200])
n_cols = sum(1 for l in open(txt) if l.startswith("# Column"))
n_rows = sum(1 for l in open(txt) if l.strip() and not l.startswith("#"))

info = run([root + "/bin/asttable", txt, "--information"])
check("asttable reads our file with all its columns and rows", info.returncode == 0 and f"Number of rows: {n_rows}" in info.stdout and len([l for l in info.stdout.splitlines() if l[:3].strip().isdigit()]) == n_cols, info.stdout[-200:] + info.stderr[:200])
full = run([root + "/bin/asttable", txt, "-c", "ra,dec,name,snr", "--range=snr,20,1e9"])
kept = [l.split() for l in full.stdout.splitlines() if l.strip() and not l.startswith("#")]
check("asttable selects by column name and range", full.returncode == 0 and 0 < len(kept) < n_rows, f"{len(kept)} of {n_rows} rows")
text_out, fits_out = work + "/g.txt", work + "/g.fits"
for out in (text_out, fits_out):
    if os.path.exists(out):
        os.remove(out)
    r = run([root + "/bin/asttable", txt, "-c", "ra,dec,name", "--range=snr,20,1e9", "-o", out])
    check(f"asttable wrote {os.path.basename(out)}", r.returncode == 0, r.stderr[:200])

unshare = ["unshare", "-rn"]
for out in (text_out, fits_out):
    r = run(unshare + [astrocrab, "batch", out])
    rows = [json.loads(l) for l in r.stdout.splitlines() if l.startswith("{")]
    rows.sort(key=lambda d: d["row"])
    same = len(rows) == len(kept) and all(
        d["name"] == k[2] and abs(d["position"]["ra"] - float(k[0])) < 1e-9 and abs(d["position"]["dec"] - float(k[1])) < 1e-9
        for d, k in zip(rows, kept))
    check(f"astrocrab batch reads {os.path.basename(out)} back with the same names and positions", same, f"{len(rows)} rows")
    # no network: a service that did not answer is never a negative
    check(f"  and without network says 'no answer', not 'nothing there' ({os.path.basename(out)})",
          all(d["counts"].get("failed", 0) > 0 and d["reason"].startswith("nothing so far, but no answer") for d in rows))

print(f"{sum(checks)}/{len(checks)} checks passed")
sys.exit(0 if all(checks) else 1)
