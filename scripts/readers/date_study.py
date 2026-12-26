#!/usr/bin/env python3
"""Does a reader INTERPRET the observation date of the NASA samples, or only hand over the text?

    python -I date_study.py WORK_DIR        (venv Python with numpy and astropy; writes WORK/results/date.csv)

Five of the eleven NASA samples carry DATE-OBS in the pre-2000 form `dd/mm/yy` (one with " GMT" after it, two with a
leading blank). Reading the HDU says nothing about that: this asks each library or program to turn the text into a date.
Tools: CFITSIO `ffs2dt`, Astropy `Time` and Astropy WCS (wcslib `datfix`), nom.tam.fits `FitsDate`, fits-well `Datetime`,
and `astrocrab doctor` (its `date` check). Nothing is assumed: every cell is a call that was made.
"""
import csv
import ctypes
import json
import os
import subprocess
import sys
import warnings

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import fitsref as F  # noqa: E402

W = os.path.abspath(sys.argv[1])
D = os.path.join(W, "data")
FILES = ["n_EUVEngc4151imgx.fits", "n_FOCx38i0101t_c0f.fits", "n_FOSy19g0309t_c2f.fits", "n_HRSz0yd020fm_c2f.fits", "n_UITfuv2582gc.fits",
         "n_FGSf64y0106m_a1f.fits", "n_NICMOSn4hk12010_mos.fits", "n_WFPC2ASSNu5780205bx.fits", "n_WFPC2u5780205r_c0fx.fits"]


def date_obs(path):
    data = open(path, "rb").read(1 << 16)
    for h in F.parse_hdus(data):
        if "DATE-OBS" in h["header"]:
            return h["header"]["DATE-OBS"]
    return None


def main():
    rows = []
    texts = {f: date_obs(os.path.join(D, f)) for f in FILES}
    # CFITSIO
    lib = ctypes.CDLL(os.path.join(W, "cfitsio", "lib", "libcfitsio.so"))
    lib.ffs2dt.argtypes = [ctypes.c_char_p, ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int)]
    from astropy.io import fits
    from astropy.time import Time
    from astropy.wcs import WCS
    # Java and fits-well in one call each
    cp = ":".join([os.path.join(W, "bin", "java2")] + [os.path.join(W, "dl", j) for j in ["nomtam.jar", "commons-compress-1.28.0.jar", "commons-io-2.20.0.jar", "commons-lang3-3.19.0.jar"]])
    vals = [t for t in texts.values() if t is not None]
    java = subprocess.run([os.path.join(W, "jdk", "bin", "java"), "-cp", cp, "DateTest"] + vals, capture_output=True, text=True).stdout.splitlines()
    jres = dict(zip(vals, java))
    fw = subprocess.run([os.path.join(W, "bin", "readers-harness"), "date"] + vals, capture_output=True, text=True).stdout.splitlines()
    fres = dict(zip(vals, [json.loads(l) for l in fw]))
    exe = os.path.join(W, "target", "release", "astrocrab")
    for f in FILES:
        t = texts[f]
        path = os.path.join(D, f)

        def add(tool, ok, parsed, note=""):
            rows.append(dict(file=f.removeprefix("n_"), date_obs_text=repr(t), tool=tool, understood=ok, parsed=parsed, note=note))
        if t is None:
            continue
        y, m, d, st = ctypes.c_int(), ctypes.c_int(), ctypes.c_int(), ctypes.c_int(0)
        lib.ffs2dt(t.encode(), ctypes.byref(y), ctypes.byref(m), ctypes.byref(d), ctypes.byref(st))
        add("CFITSIO ffs2dt", "yes" if st.value == 0 else "no", "%04d-%02d-%02d" % (y.value, m.value, d.value) if st.value == 0 else "", "status %d" % st.value)
        try:
            with warnings.catch_warnings():
                warnings.simplefilter("ignore")
                tm = Time(t)
            add("astropy Time(text)", "yes", tm.isot)
        except Exception as e:  # noqa
            add("astropy Time(text)", "no", "", str(e).splitlines()[0][:100])
        with warnings.catch_warnings(record=True):
            warnings.simplefilter("ignore")
            hdr = fits.getheader(path, 0)
            hdr2 = None
            for i in range(8):
                try:
                    h = fits.getheader(path, i)
                except Exception:
                    break
                if "DATE-OBS" in h:
                    hdr2 = h
                    break
            w = WCS(hdr2 or hdr)
            fixed = w.fix(translate_units="") or {}
            do = w.wcs.dateobs
        add("astropy.wcs (wcslib datfix)", "yes" if do and do[:2] in ("19", "20") and "/" not in do else "no", do or "", "fix report: %s" % str(fixed.get("datfix", ""))[:80])
        add("nom.tam.fits FitsDate", "yes" if "ERROR" not in jres.get(t, "") else "no", jres.get(t, "").split("=>", 1)[-1].strip()[:90])
        r = fres.get(t, {})
        add("fits-well Datetime", "yes" if r.get("ok") else "no", r.get("parsed", "")[:90] if r.get("ok") else "")
        p = subprocess.run([exe, "doctor", path, "--json", "--threads", "1"], capture_output=True, text=True, cwd=os.path.join(W, "out", "cli"))
        try:
            j = json.loads(p.stdout)
            c = next(c for c in j["checks"] if c["id"] == "date")
            add("astrocrab doctor (date check)", "yes" if c["status"] in ("ok", "warning") else "no", c.get("summary", "")[:100], "status " + c["status"])
        except Exception as e:  # noqa
            add("astrocrab doctor (date check)", "?", "", "could not parse: %s" % e)
    path = os.path.join(W, "results", "date.csv")
    with open(path, "w", newline="") as fh:
        wr = csv.DictWriter(fh, fieldnames=list(rows[0]))
        wr.writeheader()
        wr.writerows(rows)
    print(open(path).read())


if __name__ == "__main__":
    main()
