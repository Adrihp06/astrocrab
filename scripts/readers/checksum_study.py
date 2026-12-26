#!/usr/bin/env python3
"""Integrity check (DATASUM / CHECKSUM): the Astrocrab check (`crabfits::Fits::check`, what `doctor` runs) against
CFITSIO `fits_verify_chksum`, Astropy `verify_checksum`, `astfits --verify` (Gnuastro 0.23) and `fitsverify`.

    python -I checksum_study.py WORK_DIR        (needs numpy and astropy in that Python; writes WORK/results/checksum.csv)

Files are made from the study's own data: one with correct sums, one with a data byte changed after the sums were
written (DATASUM and CHECKSUM must disagree), one with a header card edited in place (only CHECKSUM must disagree),
one without sums, and the tile-compressed file that fpack wrote with sums, intact and with a byte of its heap changed.
Every verdict is compared with what is known by construction.
"""
import csv
import os
import shutil
import statistics
import subprocess
import sys
import time

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import fitsref as F  # noqa: E402

W = os.path.abspath(sys.argv[1])
D = os.path.join(W, "data")
GR = os.path.join(W, "gnuastro-root", "usr", "lib", "x86_64-linux-gnu")


def make():
    from astropy.io import fits
    src = os.path.join(D, "s_i16_plain.fits")
    good = os.path.join(D, "k_i16_sums.fits")
    with fits.open(src, memmap=False) as hl:
        hl[0].header["OBJECT"] = "TESTAAAA"
        hl.writeto(good, overwrite=True, checksum=True)
    raw = bytearray(open(good, "rb").read())
    h = F.parse_hdus(bytes(raw[:1 << 16]))[0]
    bad = bytearray(raw)
    bad[h["start"] + 12345678] ^= 0x01
    open(os.path.join(D, "k_i16_datasum_bad.fits"), "wb").write(bad)
    he = bytearray(raw)
    i = he.index(b"TESTAAAA")
    he[i:i + 8] = b"TESTBBBB"
    open(os.path.join(D, "k_i16_header_edit.fits"), "wb").write(he)
    fz = bytearray(open(os.path.join(D, "s_i16_rice_rows.fits.fz"), "rb").read())
    hs = F.parse_hdus(bytes(fz[:1 << 16]))
    fz2 = bytearray(fz)
    fz2[hs[1]["start"] + 5000000] ^= 0x01  # inside the heap of the compressed HDU
    open(os.path.join(D, "k_i16_rice_bad.fits.fz"), "wb").write(fz2)
    return [  # (file, hdu, what is true by construction: data, header)
        ("k_i16_sums.fits", 0, "agree", "agree"),
        ("k_i16_datasum_bad.fits", 0, "disagree", "disagree"),
        ("k_i16_header_edit.fits", 0, "agree", "disagree"),
        ("s_i16_plain.fits", 0, "absent", "absent"),
        ("s_i16_rice_rows.fits.fz", 1, "agree", "agree"),
        ("k_i16_rice_bad.fits.fz", 1, "disagree", "disagree"),
    ]


def norm(x):
    x = str(x)
    return {"Some(true)": "agree", "Some(false)": "disagree", "None": "absent", "1": "agree", "-1": "disagree", "0": "absent", "2": "absent"}.get(x, x)


def runner(cmd, f, hdu, reps=20, warm=3):
    import json
    p = subprocess.run(cmd + [os.path.join(D, f), str(hdu), "check", "f32", str(reps), str(warm), "1"], capture_output=True, text=True, env=dict(os.environ, LD_LIBRARY_PATH=GR))
    j = json.loads([l for l in p.stdout.splitlines() if l.startswith("{")][-1])
    return j


def main():
    cases = make()
    rows = []
    for f, hdu, want_d, want_h in cases:
        for name, cmd in (("crabfits", [os.path.join(W, "bin", "readers-harness"), "crabfits"]), ("cfitsio", [os.path.join(W, "bin", "cfitsio_runner")])):
            if not os.path.exists(cmd[-1]) and name == "cfitsio":
                cmd = [os.path.join(W, "bin", "cfitsio_runner")]
            j = runner(cmd, f, hdu)
            t = [x / 1e6 for x in j.get("times_ns", [])]
            rows.append(dict(file=f, tool=name, kind="in-process (open + verify)", data=norm(j.get("data")), header=norm(j.get("whole")), want_data=want_d, want_header=want_h,
                             median_ms=round(statistics.median(t), 2) if t else "", p95_ms=round(sorted(t)[int(0.95 * len(t)) - 1], 2) if t else "", note=j.get("msg", "")))
        # Astropy in-process
        from astropy.io import fits
        ts, res = [], None
        for i in range(23):
            t0 = time.perf_counter()
            with fits.open(os.path.join(D, f), checksum=False, memmap=False) as hl:
                res = (hl[hdu].verify_datasum(), hl[hdu].verify_checksum())
            if i >= 3:
                ts.append((time.perf_counter() - t0) * 1e3)
        rows.append(dict(file=f, tool="astropy", kind="in-process (open + verify)", data=norm(res[0]), header=norm(res[1]), want_data=want_d, want_header=want_h,
                         median_ms=round(statistics.median(ts), 2), p95_ms=round(sorted(ts)[int(0.95 * len(ts)) - 1], 2), note="verify_datasum / verify_checksum"))
        # command-line programs: whole process
        for name, cmd, parse in (
            ("astfits --verify", [os.path.join(W, "gnuastro-root", "usr", "bin", "astfits"), "-v", "--minmapsize=1000000000", "--hdu=%d" % hdu, os.path.join(D, f)], "astfits"),
            ("fitsverify", [os.path.join(W, "cfitsio", "bin", "fitsverify"), "-q", os.path.join(D, f)], "fitsverify"),
        ):
            ts = []
            out = ""
            for i in range(23):
                t0 = time.perf_counter()
                p = subprocess.run(cmd, capture_output=True, text=True, env=dict(os.environ, LD_LIBRARY_PATH=GR))
                if i >= 3:
                    ts.append((time.perf_counter() - t0) * 1e3)
                out = p.stdout + p.stderr
            if parse == "astfits":
                g = lambda k: next((l.split(":", 1)[1].strip() for l in out.splitlines() if l.startswith(k)), "")
                d, h = g("DATASUM"), g("CHECKSUM")
                m = lambda s: "agree" if s == "Verified" else ("absent" if "not" in s.lower() or s == "" else "disagree")
                data, head = m(d), m(h)
                note = "DATASUM: %s; CHECKSUM: %s" % (d, h)
            else:
                data = head = ""
                note = out.strip().replace("\n", " ")[:160] + " | exit %d" % p.returncode
            rows.append(dict(file=f, tool=name, kind="whole process", data=data, header=head, want_data=want_d, want_header=want_h,
                             median_ms=round(statistics.median(ts), 2), p95_ms=round(sorted(ts)[int(0.95 * len(ts)) - 1], 2), note=note))
        print(f, "done", file=sys.stderr, flush=True)
    path = os.path.join(W, "results", "checksum.csv")
    with open(path, "w", newline="") as fh:
        wr = csv.DictWriter(fh, fieldnames=list(rows[0]))
        wr.writeheader()
        wr.writerows(rows)
    for f, *_ in cases:
        if f.startswith("k_"):
            os.remove(os.path.join(D, f))


if __name__ == "__main__":
    main()
