#!/usr/bin/env python3
"""Damages real FITS files in many ways and checks that `astrocrab doctor` never panics, never hangs and always ends with
one of its own exit codes (0, 2, 3, 4 for a finding; 1 for a command that cannot run).

  doctor_fuzz.py BINARY [RUNS] [FILE...]

Each run takes one of the files (by default site/sky.fits, site/field.fits and the compressed samples of crabfits) and
truncates it at a random place, flips random bytes, overwrites a run of bytes with 0xff or zeros, or edits a keyword value in
the header. The seed is fixed, so the same runs are made each time. Work files live in
~/.cache/astrocrab-work/stage-3/fuzz and are removed at the end. The summary is printed as JSON."""
import collections, json, random, shutil, subprocess, sys
from pathlib import Path
import os
WORKBASE = Path(os.environ.get("ASTROCRAB_WORK", Path.home() / ".cache/astrocrab-work"))

BINARY = sys.argv[1]
RUNS = int(sys.argv[2]) if len(sys.argv) > 2 else 300
HERE = Path(__file__).resolve().parent.parent
FILES = [Path(f) for f in sys.argv[3:]] or [HERE / "site/sky.fits", HERE / "site/field.fits", HERE / "crabfits/tests/samples/ztf_sky.fits",
                                          HERE / "crabfits/tests/samples/rice_u16_tiles.fits", HERE / "crabfits/tests/samples/sdss_sky.fits"]
WORK = WORKBASE / "stage-3/fuzz"
WORK.mkdir(parents=True, exist_ok=True)
rng = random.Random(2026)
outcomes = collections.Counter()
bad = []
try:
    for run in range(RUNS):
        source = rng.choice(FILES)
        raw = bytearray(source.read_bytes())
        kind = rng.choice(["truncate", "flip", "fill", "keyword", "header-blank"])
        if kind == "truncate":
            raw = raw[: rng.randrange(0, len(raw))]
        elif kind == "flip":
            for _ in range(rng.randrange(1, 40)):
                raw[rng.randrange(len(raw))] ^= 1 << rng.randrange(8)
        elif kind == "fill":
            at = rng.randrange(len(raw))
            n = rng.randrange(1, 4000)
            raw[at : at + n] = bytes([rng.choice([0, 255])]) * len(raw[at : at + n])
        elif kind == "keyword":
            for key in [b"NAXIS1  =", b"BITPIX  =", b"CRVAL1  =", b"CD1_1   =", b"CTYPE1  =", b"CRPIX1  =", b"DATE-OBS="]:
                i = raw.find(key)
                if i >= 0 and rng.random() < 0.5:
                    raw[i + 10 : i + 30] = bytes(rng.choice(b"0123456789.-E' ") for _ in range(20))
        else:
            i = raw.find(b"END" + b" " * 77)
            if i > 0:
                raw[i : i + 3] = b"   "
        path = WORK / "f.fits"
        path.write_bytes(raw)
        try:
            r = subprocess.run([BINARY, "doctor", str(path), "--json"], capture_output=True, text=True, timeout=60)
        except subprocess.TimeoutExpired:
            bad.append({"run": run, "kind": kind, "file": source.name, "problem": "timeout"})
            continue
        ok_json = False
        try:
            json.loads(r.stdout)
            ok_json = True
        except ValueError:
            pass
        outcomes[r.returncode] += 1
        if "panicked" in r.stderr or r.returncode not in (0, 1, 2, 3, 4) or (r.returncode != 1 and not ok_json):
            bad.append({"run": run, "kind": kind, "file": source.name, "exit": r.returncode, "stderr": r.stderr[:300]})
            shutil.copy(path, WORK / f"bad{run}.fits")
finally:
    shown = json.dumps({"runs": RUNS, "exit_codes": dict(sorted(outcomes.items())), "problems": bad}, indent=1)
    shutil.rmtree(WORK, ignore_errors=True)
print(shown)
