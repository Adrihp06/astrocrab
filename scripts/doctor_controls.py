#!/usr/bin/env python3
"""Measures `astrocrab doctor` on synthetic fields whose truth is known, and writes the table of results as JSON.

  doctor_controls.py BINARY [OUTDIR [GNUASTRO_ROOT]]

The sky positions of the stars come from a TAN projection written here, in Python, and not from the program under
test; the reference catalogue is made from them, so it is independent of the WCS in each header. Controls:

* shift: the header is displaced by 0.2 to 60 pixels in six directions: is the shift found, and how close to the truth?
* scale: the header scale is wrong by 1% to 20%: is it found, and is the ratio the one that was put in?
* turn: the header is turned by 0.1 to 5 degrees: where does the method stop finding it?
* density: 3 to 100 stars in the frame: where does the answer change from "not evaluable" to a measurement?
* faint: stars of 6 to 40 times the noise.
* rough reference: catalogue positions off by 0.1 to 0.6 pixels, and up to 30% of the stars displaced by 3 to 6 pixels.
* unrelated: a catalogue of other stars with the same density, 60 times: it must never be taken for a confirmation.
* time: 512, 1024 and 2048 pixel frames, wall clock of the whole process, median of 5 runs.
* integrity (only with GNUASTRO_ROOT: a folder where the official Debian packages of Gnuastro were unpacked with
  `dpkg-deb -x`, nothing installed): `astfits --verify` and doctor are given the same files, intact, with a changed pixel and
  with a changed header, and their verdicts on DATASUM and CHECKSUM are compared. Gnuastro has no equivalent of the rest of
  doctor (the WCS against catalogued stars, the date, the scale, saturation), so nothing else is compared and no speed is
  compared either: `astfits --verify` is only the first of the checks of a doctor run.

Work files live in ~/.cache/astrocrab-work/stage-3/controls and are removed at the end."""
import array, json, math, os, random, shutil, statistics, subprocess, sys, time
from pathlib import Path
WORKBASE = Path(os.environ.get("ASTROCRAB_WORK", Path.home() / ".cache/astrocrab-work"))

BINARY = sys.argv[1]
OUT = Path(sys.argv[2]) if len(sys.argv) > 2 else WORKBASE / "stage-3/out"
ROOT = Path(sys.argv[3]) if len(sys.argv) > 3 else None
HERE = Path(__file__).resolve().parent.parent
WORK = WORKBASE / "stage-3/controls"


class Wcs:
    def __init__(self, size, arcsec=1.0, turn=20.0, crval=(150.0, 2.0)):
        s, c = math.sin(math.radians(turn)), math.cos(math.radians(turn))
        k = arcsec / 3600.0
        self.cd = [[-c * k, -s * k], [-s * k, c * k]]
        self.crval, self.crpix = crval, (size / 2 + 0.5, size / 2 + 0.5)

    def to_sky(self, x, y):
        dx, dy = x - self.crpix[0], y - self.crpix[1]
        xi = math.radians(self.cd[0][0] * dx + self.cd[0][1] * dy)
        eta = math.radians(self.cd[1][0] * dx + self.cd[1][1] * dy)
        a0, d0 = map(math.radians, self.crval)
        rho = math.hypot(xi, eta)
        c = math.atan(rho)
        sc, cc = math.sin(c), math.cos(c)
        dec = math.asin(cc * math.sin(d0) + (eta * sc * math.cos(d0) / rho if rho else 0.0))
        ra = a0 + math.atan2(xi * sc, rho * math.cos(d0) * cc - eta * math.sin(d0) * sc)
        return math.degrees(ra) % 360.0, math.degrees(dec)

    def cards(self):
        v = lambda k, x: f"{k:<8}= {x:>20}"
        return [v("CTYPE1", "'RA---TAN'"), v("CTYPE2", "'DEC--TAN'"), v("CRVAL1", repr(self.crval[0])),
                v("CRVAL2", repr(self.crval[1])), v("CRPIX1", repr(self.crpix[0])), v("CRPIX2", repr(self.crpix[1])),
                v("CD1_1", repr(self.cd[0][0])), v("CD1_2", repr(self.cd[0][1])), v("CD2_1", repr(self.cd[1][0])),
                v("CD2_2", repr(self.cd[1][1]))]


def stars(size, n, seed, low=150.0, high=4000.0):
    rng, out = random.Random(seed), []
    while len(out) < n:
        x, y = 25 + rng.random() * (size - 50), 25 + rng.random() * (size - 50)
        if all(math.hypot(a - x, b - y) >= 20 for a, b, _ in out):
            out.append((x, y, low * (high / low) ** rng.random()))
    return out


def write_fits(path, size, star_list, cards, seed=3):
    rng = random.Random(seed)
    img = array.array("f", (100.0 + rng.gauss(0, 1) for _ in range(size * size)))
    for sx, sy, amp in star_list:
        for y in range(max(1, int(sy) - 11), min(size, int(sy) + 11) + 1):
            for x in range(max(1, int(sx) - 11), min(size, int(sx) + 11) + 1):
                img[(y - 1) * size + x - 1] += amp * math.exp(-((x - sx) ** 2 + (y - sy) ** 2) / (2 * 1.7 ** 2))
    img.byteswap()
    head = ["SIMPLE  =                    T", "BITPIX  =                  -32", "NAXIS   =                    2",
            f"NAXIS1  = {size:>20}", f"NAXIS2  = {size:>20}", *cards, "END"]
    text = "".join(f"{c:<80}" for c in head)
    text += " " * (-len(text) % 2880)
    data = img.tobytes()
    path.write_bytes(text.encode() + data + b"\0" * (-len(data) % 2880))


def write_catalogue(path, wcs, star_list, size, extra=60, seed=5, jitter=0.0, outliers=0.0):
    """Positions off by `jitter` pixels, and a share `outliers` of the stars displaced by 3 to 6 pixels."""
    rng = random.Random(seed)
    rows = ["name,ra,dec,kind,mag"]
    for i, (x, y, amp) in enumerate(star_list):
        x, y = x + rng.gauss(0, jitter), y + rng.gauss(0, jitter)
        if rng.random() < outliers:
            r, a = 3 + 3 * rng.random(), 6.2832 * rng.random()
            x, y = x + r * math.cos(a), y + r * math.sin(a)
        ra, dec = wcs.to_sky(x, y)
        rows.append(f"S{i},{ra:.9f},{dec:.9f},star,{22 - 2.5 * math.log10(amp):.2f}")
    for i in range(extra):
        ra, dec = wcs.to_sky(1 + rng.random() * size, 1 + rng.random() * size)
        rows.append(f"F{i},{ra:.9f},{dec:.9f},star,{21.5 + rng.random():.2f}")
    path.write_text("\n".join(rows) + "\n")


CAMERA = [f"{'DATE-OBS':<8}= {chr(39) + '2024-05-06T01:02:03.000' + chr(39):>20}", f"{'EXPTIME':<8}= {60:>20}"]


def doctor(fits, cat):
    t = time.perf_counter()
    r = subprocess.run([BINARY, "doctor", str(fits), "--catalogue", str(cat), "--json"], capture_output=True, text=True)
    elapsed = time.perf_counter() - t
    return r.returncode, json.loads(r.stdout), elapsed


def astro(v):
    return next(c for c in v["checks"] if c["id"] == "astrometry")


def scale_check(v):
    return next(c for c in v["checks"] if c["id"] == "scale")


def field(name, size=512, n=120, seed=11, shift=(0.0, 0.0), k=1.0, turn=0.0, low=150.0, high=4000.0, extra=60, jitter=0.0, outliers=0.0):
    truth = Wcs(size)
    s = stars(size, n, seed, low, high)
    cat = WORK / f"{name}.csv"
    write_catalogue(cat, truth, s, size, extra, jitter=jitter, outliers=outliers)
    w = Wcs(size, turn=20.0 + turn)
    w.cd = [[x * k for x in row] for row in w.cd]
    w.crpix = (w.crpix[0] + shift[0], w.crpix[1] + shift[1])
    fits = WORK / f"{name}.fits"
    write_fits(fits, size, s, w.cards() + CAMERA, seed=3 + seed)
    return fits, cat


def gnuastro_integrity():
    """Verdicts of `astfits --verify` and of doctor on the same files: intact, one pixel changed, one header byte changed."""
    astfits = ROOT / "usr/bin/astfits" if ROOT else None
    if not astfits or not astfits.exists():
        return {"compared": False, "why": "no GNUASTRO_ROOT given or no astfits in it: nothing was compared"}
    env = dict(os.environ, LD_LIBRARY_PATH=str(ROOT / "usr/lib/x86_64-linux-gnu") + ":" + os.environ.get("LD_LIBRARY_PATH", ""))

    def gnu(*args):
        r = subprocess.run([str(astfits), "--quiet", *args], capture_output=True, text=True, env=env)
        return r.returncode, r.stdout + r.stderr

    base = WORK / "sum.fits"
    shutil.copy(HERE / "site/sky.fits", base)
    code, out = gnu(str(base), "-h0", "--write=checksum")
    version = subprocess.run([str(astfits), "--version"], capture_output=True, text=True, env=env).stdout.splitlines()[0]
    raw = base.read_bytes()
    data_start = raw.index(b"END" + b" " * 77) + 80
    data_start += -data_start % 2880
    cases = {"intact": raw}
    pixel = bytearray(raw)
    pixel[data_start + 5000] ^= 1
    cases["one pixel changed"] = bytes(pixel)
    header = bytearray(raw)
    at = header.index(b"SURVEY")
    header[at + 2] ^= 1  # a letter of a keyword name, in the header and not in the data
    cases["one header byte changed"] = bytes(header)
    rows = []
    for name, content in cases.items():
        path = WORK / "case.fits"
        path.write_bytes(content)
        _, text = gnu(str(path), "-h0", "--verify")
        verdict = {line.split(":")[0].strip(): line.split(":", 1)[1].strip() for line in text.splitlines() if line.startswith(("DATASUM", "CHECKSUM"))}
        r = subprocess.run([BINARY, "doctor", str(path), "--json"], capture_output=True, text=True)
        m = json.loads(r.stdout)["checks"][0]["measurements"]
        ours = {"DATASUM": {True: "Verified", False: "INCORRECT", None: "NOT-PRESENT"}[m["datasum_agrees"]],
                "CHECKSUM": {True: "Verified", False: "INCORRECT", None: "NOT-PRESENT"}[m["checksum_agrees"]]}
        rows.append({"case": name, "astfits": verdict, "doctor": ours, "same_verdict": verdict == ours})
    return {"compared": True, "gnuastro": version, "write_checksum_exit": code, "cases": rows,
            "all_same": all(r["same_verdict"] for r in rows)}


def main():
    WORK.mkdir(parents=True, exist_ok=True)
    OUT.mkdir(parents=True, exist_ok=True)
    result = {"binary": BINARY}
    try:
        rows = []
        for mag in [0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0]:
            for d in range(6):
                shift = (mag * math.cos(d * 1.0472 + 0.3), mag * math.sin(d * 1.0472 + 0.3))
                code, v, _ = doctor(*field("shift", shift=shift, seed=20 + d))
                a = astro(v)
                m = a["measurements"].get("model")
                got = m["shift_of_centre_pixels"] if m else None
                rows.append({"shift_px": mag, "status": a["status"], "exit": code,
                             "error_px": math.hypot(got[0] - shift[0], got[1] - shift[1]) if got else None})
        result["shift"] = rows
        errs = [r["error_px"] for r in rows if r["error_px"] is not None]
        result["shift_summary"] = {"runs": len(rows), "found": len(errs), "max_error_px": max(errs), "median_error_px": statistics.median(errs)}
        rows = []
        for k in [0.8, 0.9, 0.97, 0.99, 1.01, 1.03, 1.1, 1.2]:
            code, v, _ = doctor(*field("scale", k=k))
            a, s = astro(v), scale_check(v)
            st = s["measurements"].get("stars")
            rows.append({"wcs_scale_factor": k, "status": a["status"], "exit": code, "expected_true_over_wcs": 1 / k,
                         "recovered": st["true_over_wcs_scale"] if st else None})
        result["scale"] = rows
        rows = []
        for t in [0.1, 0.25, 0.5, 1.0, 2.0, 5.0]:
            code, v, _ = doctor(*field("turn", turn=t))
            a = astro(v)
            m = a["measurements"].get("model")
            rows.append({"turn_degrees": t, "status": a["status"], "exit": code,
                         "recovered_degrees": m["rotation_degrees"] if m else None})
        result["turn"] = rows
        rows = []
        for n in [3, 5, 6, 8, 12, 20, 50, 100]:
            code, v, _ = doctor(*field("dens", n=n, shift=(2.0, -1.0), extra=0))
            a = astro(v)
            rows.append({"stars": n, "status": a["status"], "exit": code, "summary": a["summary"][:110]})
        result["density"] = rows
        rows = []
        for low, high in [(6.0, 40.0), (10.0, 60.0)]:
            code, v, _ = doctor(*field("faint", n=120, shift=(2.0, -1.0), low=low, high=high))
            a = astro(v)
            m = a["measurements"].get("model")
            rows.append({"amplitude_range_sigma": [low, high], "status": a["status"], "associations": a["measurements"].get("associations"),
                         "stars_detected_usable": a["measurements"].get("stars_detected_usable"),
                         "shift_found": m["shift_of_centre_pixels"] if m else None})
        result["faint"] = rows
        rows = []
        for jitter, outliers in [(0.1, 0.0), (0.3, 0.0), (0.6, 0.0), (0.3, 0.12), (0.3, 0.3)]:
            errs = []
            for seed in range(8):
                code, v, _ = doctor(*field("rough", seed=40 + seed, shift=(2.0, -1.0), jitter=jitter, outliers=outliers))
                m = astro(v)["measurements"].get("model")
                errs.append(math.hypot(m["shift_of_centre_pixels"][0] - 2.0, m["shift_of_centre_pixels"][1] + 1.0) if m else None)
            found = [e for e in errs if e is not None]
            rows.append({"reference_jitter_px": jitter, "reference_outliers": outliers, "runs": 8, "found": len(found),
                         "max_error_px": max(found) if found else None})
        result["rough_reference"] = rows
        fp = 0
        statuses = {}
        for seed in range(60):
            truth = Wcs(512)
            image_stars = stars(512, 100, 100 + seed)
            other = stars(512, 160, 900 + seed)
            cat = WORK / "unrelated.csv"
            write_catalogue(cat, truth, other, 512, 0)
            fits = WORK / "unrelated.fits"
            write_fits(fits, 512, image_stars, truth.cards() + CAMERA, seed=7 + seed)
            code, v, _ = doctor(fits, cat)
            a = astro(v)
            statuses[a["status"]] = statuses.get(a["status"], 0) + 1
            fp += "associations" in a["measurements"]
        result["unrelated"] = {"runs": 60, "taken_for_a_confirmation": fp, "statuses": statuses}
        rows = []
        for size, n in [(512, 120), (1024, 300), (2048, 600)]:
            fits, cat = field("time", size=size, n=n)
            times = [doctor(fits, cat)[2] for _ in range(5)]
            rows.append({"size": size, "stars": n, "median_seconds": statistics.median(times), "min_seconds": min(times)})
        result["time"] = rows
        result["integrity_against_gnuastro"] = gnuastro_integrity()
    finally:
        shutil.rmtree(WORK, ignore_errors=True)
    (OUT / "doctor-controls.json").write_text(json.dumps(result, indent=1))
    print(json.dumps({k: v for k, v in result.items() if k not in ("shift",)}, indent=1))


main()
