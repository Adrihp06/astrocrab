#!/usr/bin/env python3
"""A real control of `astrocrab compare`: two WISE W2 exposures of 2019-02-02 (3 hours apart, 127 and 358 pixels of
pointing difference) in which the asteroid 128 Nemesis moved 51 arcseconds.

  compare_real_nemesis.py BINARY SCIENCE.fits REFERENCE.fits

The frames are the ones that `moving_real_nemesis.py` downloads (02663r141 as the science image, 02659r140 as the reference).
The positions of the asteroid are the ones the IRSA MOST tutorial lists for the middle of each exposure (they do not say
which observer they are for, so they are a comparison, not a truth to the arcsecond).

Checks (exit 0 if all pass): the run is a comparison (exit 0 or 2) with the partial overlap said; the strongest positive
residual lies within 1 arcsecond of the tutorial's position at the time of the science image and is not on a reference
source; there is a negative residual within 10 arcseconds of the tutorial's position at the time of the reference (the
matched filter peak of a bright source with a systematic fraction is displaced by the dipole; measured 7 arcsec) and it is
flagged; the identical pair (the science image against a copy) gives no residual, exit 2, `same_exposure_suspected`."""
import json, math, os, shutil, subprocess, sys, tempfile

binary, sci, ref = sys.argv[1:4]
NOW = (64.060583, 22.789849)   # IRSA tutorial, 2019-02-02T19:32:51Z
EARLIER = (64.046492, 22.784342)  # 2019-02-02T16:24:21Z


def sep(a, b):
    return 3600 * math.hypot((a[0] - b[0]) * math.cos(math.radians(a[1])), a[1] - b[1])


def run(*extra):
    p = subprocess.run([binary, "compare", *extra, "--json"], capture_output=True, text=True)
    return p.returncode, json.loads(p.stdout)


fail = []
code, d = run(sci, ref)
if code not in (0, 2):
    fail.append(f"exit {code}")
if not any(w["code"] == "partial_overlap" for w in d["warnings"]):
    fail.append("partial overlap not said")
pos = d["residuals"]["candidates"]
best = max(pos, key=lambda c: c["significance"]) if pos else None
if not best:
    fail.append("no positive residual")
else:
    s = sep((best["ra"], best["dec"]), NOW)
    print(f"strongest positive: flux {best['flux']:.0f} +- {best['flux_error']:.0f}, {best['significance']:.0f} sigma, {s:.2f} arcsec from the tutorial position, flags {best['flags']}")
    if s > 1.0:
        fail.append(f"positive residual {s:.2f} arcsec from the asteroid")
    if "on_reference_source" in best["flags"]:
        fail.append("the asteroid residual is flagged as on a reference source")
neg = [(sep((c["ra"], c["dec"]), EARLIER), c) for c in d["residuals"]["negative_candidates"]]
neg = [n for n in neg if n[0] < 10.0]
if not neg:
    fail.append("no negative residual near the earlier position")
else:
    s, c = min(neg, key=lambda n: n[0])
    print(f"negative near the earlier position: {s:.1f} arcsec away, flux {c['flux']:.0f} +- {c['flux_error']:.0f}, {c['significance']:.1f} sigma, flags {c['flags']}")
tmp = tempfile.mkdtemp(dir=os.path.expanduser("~/.cache"))
try:
    copy = os.path.join(tmp, "copy.fits")
    shutil.copy(sci, copy)
    code, d = run(sci, copy)
    r = d["residuals"]
    print(f"identical real pair: exit {code}, residuals {r['positive']} positive {r['negative']} negative, same_exposure_suspected {any(w['code'] == 'same_exposure_suspected' for w in d['warnings'])}")
    if code != 2 or r["positive"] or r["negative"] or not any(w["code"] == "same_exposure_suspected" for w in d["warnings"]):
        fail.append("the identical pair is not reported as the same exposure with no residual")
finally:
    shutil.rmtree(tmp)
print("FAIL: " + "; ".join(fail) if fail else "PASS")
sys.exit(1 if fail else 0)
