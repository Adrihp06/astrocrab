#!/usr/bin/env python3
"""Builds the control exposures of `astrocrab moving` from a seed, and measures the program on them.

  moving_controls.py BINARY make [OUTDIR]     the small set of control FITS files with EXPECTED.json and EXPECTED.md
  moving_controls.py BINARY measure [OUTDIR]  injected movers and null fields: recall, false positives, errors (JSON)

The truth (sky positions of stars, of the movers, the pointing of each exposure) comes from a TAN projection written here, in
plain Python, not from the program under test. Nothing uses the network. Work files live in
~/.cache/astrocrab-work/stage-4/work and are removed at the end of `measure`.

What is simulated, said once: stars and movers are Gaussians (sigma 1.5 pixels) on white noise, the movers do not trail,
the dates are written by this script (the set `no_date` leaves one out), and the satellite of `satellite` follows a
straight line of the sky that this script also writes as an ephemeris. None of it is a real observation."""
import array, json, math, os, random, shutil, statistics, subprocess, sys, time
from datetime import datetime, timedelta, timezone
from pathlib import Path
WORKBASE = Path(os.environ.get("ASTROCRAB_WORK", Path.home() / ".cache/astrocrab-work"))

BINARY = sys.argv[1]
MODE = sys.argv[2] if len(sys.argv) > 2 else "make"
OUT = Path(sys.argv[3]) if len(sys.argv) > 3 else WORKBASE / "stage-4/controls/set"
WORK = WORKBASE / "stage-4/work"
SIGMA = 1.5
SCALE = 1.0  # arcsec per pixel
T0 = datetime(2026, 3, 14, 3, 0, 0, tzinfo=timezone.utc)


class Tan:
    def __init__(self, crval, size, scale=SCALE, turn=0.0):
        s, c = math.sin(math.radians(turn)), math.cos(math.radians(turn))
        k = scale / 3600.0
        self.cd = [[-c * k, -s * k], [-s * k, c * k]]
        self.crval, self.crpix, self.size = crval, (size / 2 + 0.5, size / 2 + 0.5), size

    def offsets_to_sky(self, xi, eta):  # arcsec east, north
        x, y = math.radians(xi / 3600.0), math.radians(eta / 3600.0)
        a0, d0 = map(math.radians, self.crval)
        rho = math.hypot(x, y)
        c = math.atan(rho)
        sc, cc = math.sin(c), math.cos(c)
        dec = math.asin(cc * math.sin(d0) + (y * sc * math.cos(d0) / rho if rho else 0.0))
        ra = a0 + math.atan2(x * sc, rho * math.cos(d0) * cc - y * math.sin(d0) * sc)
        return math.degrees(ra) % 360.0, math.degrees(dec)

    def sky_to_offsets(self, ra, dec):
        a0, d0 = map(math.radians, self.crval)
        a, d = math.radians(ra), math.radians(dec)
        da = a - a0
        cc = math.sin(d0) * math.sin(d) + math.cos(d0) * math.cos(d) * math.cos(da)
        x = math.cos(d) * math.sin(da) / cc
        y = (math.cos(d0) * math.sin(d) - math.sin(d0) * math.cos(d) * math.cos(da)) / cc
        return math.degrees(x) * 3600.0, math.degrees(y) * 3600.0

    def to_sky(self, px, py):
        dx, dy = px - self.crpix[0], py - self.crpix[1]
        xi = (self.cd[0][0] * dx + self.cd[0][1] * dy) * 3600.0
        eta = (self.cd[1][0] * dx + self.cd[1][1] * dy) * 3600.0
        return self.offsets_to_sky(xi, eta)

    def to_pix(self, ra, dec):
        xi, eta = self.sky_to_offsets(ra, dec)
        xi, eta = xi / 3600.0, eta / 3600.0
        det = self.cd[0][0] * self.cd[1][1] - self.cd[0][1] * self.cd[1][0]
        dx = (self.cd[1][1] * xi - self.cd[0][1] * eta) / det
        dy = (self.cd[0][0] * eta - self.cd[1][0] * xi) / det
        return dx + self.crpix[0], dy + self.crpix[1]

    def cards(self):
        v = lambda k, x: f"{k:<8}= {x:>20}"
        return [v("CTYPE1", "'RA---TAN'"), v("CTYPE2", "'DEC--TAN'"), v("CRVAL1", repr(self.crval[0])),
                v("CRVAL2", repr(self.crval[1])), v("CRPIX1", repr(self.crpix[0])), v("CRPIX2", repr(self.crpix[1])),
                v("CD1_1", repr(self.cd[0][0])), v("CD1_2", repr(self.cd[0][1])), v("CD2_1", repr(self.cd[1][0])),
                v("CD2_2", repr(self.cd[1][1]))]


def stamp(t, key="DATE-OBS"):
    return f"{key:<8}= '{t.strftime('%Y-%m-%dT%H:%M:%S.%f')[:-3]}'"


def write_fits(path, size, pixels, cards):
    head = ["SIMPLE  =                    T", "BITPIX  =                  -32", "NAXIS   =                    2",
            f"NAXIS1  = {size:>20}", f"NAXIS2  = {size:>20}"] + cards + ["END"]
    raw = "".join(f"{c:<80}" for c in head).encode()
    raw += b" " * (-len(raw) % 2880)
    data = array.array("f", pixels)
    data.byteswap()
    body = data.tobytes()
    body += b"\0" * (-len(body) % 2880)
    Path(path).write_bytes(raw + body)


def render(size, rng, level, bumps, hot):
    """bumps: (x, y, amplitude) Gaussians in pixels (1-based). hot: (x, y, amplitude) single pixels."""
    px = [level + rng.gauss(0.0, 1.0) for _ in range(size * size)]
    reach = 8
    for x, y, amp in bumps:
        for j in range(max(1, int(y) - reach), min(size, int(y) + reach) + 1):
            for i in range(max(1, int(x) - reach), min(size, int(x) + reach) + 1):
                px[(j - 1) * size + i - 1] += amp * math.exp(-((i - x) ** 2 + (j - y) ** 2) / (2 * SIGMA ** 2))
    for x, y, amp in hot:
        if 1 <= x <= size and 1 <= y <= size:
            px[(int(y) - 1) * size + int(x) - 1] += amp
    return px


class Case:
    """Exposures of one field: stars fixed in the sky, movers, hot pixels fixed on the sensor, pointings and times."""

    def __init__(self, name, seed, size=256, crval=(150.0, 2.0), n=4, step_s=1800.0, start=T0, exposure=30.0,
                 offsets=None, stars=40, star_amp=(40.0, 400.0), hot_pixels=(), hot_column=None, no_date=(), turn=17.0):
        self.name, self.size, self.n, self.rng = name, size, n, random.Random(seed)
        self.base = Tan(crval, size, turn=turn)
        self.times = [start + timedelta(seconds=step_s * k) for k in range(n)]
        self.exposure = exposure
        self.offsets = offsets or [(0.0, 0.0)] * n
        self.hot_pixels, self.hot_column, self.no_date = list(hot_pixels), hot_column, set(no_date)
        self.stars = []
        for _ in range(stars):
            x, y = self.rng.uniform(30, size - 30), self.rng.uniform(30, size - 30)
            ra, dec = self.base.to_sky(x, y)
            self.stars.append((ra, dec, star_amp[0] * (star_amp[1] / star_amp[0]) ** self.rng.random()))
        self.movers = []  # dicts: name, xi0, eta0 (arcsec at t0), rate (arcsec/hour), pa (deg), amp, missing (frames)
        self.t0 = start

    def tan_of(self, k):
        dx, dy = self.offsets[k]
        t = Tan(self.base.to_sky(self.base.crpix[0] + dx, self.base.crpix[1] + dy), self.size, turn=0.0)
        t.cd = self.base.cd
        return t

    def mover_sky(self, m, when):
        h = (when - self.t0).total_seconds() / 3600.0
        xi = m["xi0"] + m["rate"] * h * math.sin(math.radians(m["pa"]))
        eta = m["eta0"] + m["rate"] * h * math.cos(math.radians(m["pa"]))
        return self.base.offsets_to_sky(xi, eta)

    def mid(self, k):
        return self.times[k] + timedelta(seconds=self.exposure / 2)

    def mover_pixel_truth(self, m, k):
        """Position (ra, dec) of a mover at the middle of exposure k."""
        return self.mover_sky(m, self.mid(k))

    def write(self, directory, seed_offset=0):
        directory = Path(directory)
        directory.mkdir(parents=True, exist_ok=True)
        files = []
        for k in range(self.n):
            tan = self.tan_of(k)
            rng = random.Random(f"{self.name}-{k}-{seed_offset}")
            bumps = []
            for ra, dec, amp in self.stars:
                x, y = tan.to_pix(ra, dec)
                bumps.append((x, y, amp))
            for m in self.movers:
                if k in m.get("missing", ()):
                    continue
                x, y = tan.to_pix(*self.mover_pixel_truth(m, k))
                bumps.append((x, y, m["amp"]))
            hot = list(self.hot_pixels)
            if self.hot_column:
                x, amp, ys = self.hot_column
                hot += [(x, y, amp) for y in ys]
            px = render(self.size, rng, 100.0, bumps, hot)
            cards = tan.cards() + [f"{'EXPTIME':<8}= {self.exposure:>20}"]
            if k not in self.no_date:
                cards.append(stamp(self.times[k]))
            cards.append(f"{'TELESCOP':<8}= 'SIMULATED'")
            cards.append(f"{'OBSCODE':<8}= '568'")
            name = f"{self.name}_{k + 1}.fits"
            write_fits(directory / name, self.size, px, cards)
            files.append(str(directory / name))
        return files


def run(args, **kw):
    t = time.time()
    r = subprocess.run([BINARY, "moving", *args, "--json"], capture_output=True, text=True, timeout=600)
    try:
        v = json.loads(r.stdout)
    except Exception:
        v = {"error": r.stderr[-400:] + r.stdout[-200:]}
    return r.returncode, v, time.time() - t


def truth_rate_pa(m):
    return m["rate"], m["pa"]


def pa_diff(a, b):
    d = (a - b) % 360.0
    return min(d, 360.0 - d)


def judge(case, v, mover):
    """The candidate that has the mover's rate and position, if any, and its errors."""
    best = None
    k0 = next((k for k in range(case.n) if k not in mover.get("missing", ())), 0)
    for c in v.get("candidates", []):
        mo = c["motion"]
        ra, dec = case.mover_pixel_truth(mover, k0)
        s = mo["start"]
        # the candidate's first source against the truth at the same exposure
        d0 = c["detections"][0]
        k = d0["exposure"] - 1
        tra, tdec = case.mover_pixel_truth(mover, k)
        sep = math.hypot((d0["ra_deg"] - tra) * math.cos(math.radians(tdec)), d0["dec_deg"] - tdec) * 3600.0
        if sep < 6.0:
            best = (c, sep)
            break
    if not best:
        return None
    c, sep = best
    mo = c["motion"]
    T = mover_span(case, c)
    rate_bound = 2.0 * SCALE / (T / 3600.0)  # one pixel at each end, in arcsec/hour
    return {"rate_error": mo["rate_arcsec_per_hour"] - mover["rate"], "rate_bound": rate_bound,
            "pa_error": pa_diff(mo["position_angle_deg"], mover["pa"]), "span_s": T,
            "pa_bound": math.degrees(math.atan2(rate_bound, mover["rate"])),
            "exposures": c["exposures_in_track"], "id": c["id"]}


def miss_cause(case, mover):
    """Why a mover could not be found, from the truth: it is on a star, it is too short, or it left the frame."""
    pix = [case.tan_of(k).to_pix(*case.mover_pixel_truth(mover, k)) for k in range(case.n)]
    total = math.hypot(pix[-1][0] - pix[0][0], pix[-1][1] - pix[0][1])
    if any(not (8 <= x <= case.size - 8 and 8 <= y <= case.size - 8) for x, y in pix):
        return "left_the_frame_or_at_the_edge"
    for k, (x, y) in enumerate(pix):
        for ra, dec, amp in case.stars:
            sx, sy = case.tan_of(k).to_pix(ra, dec)
            if math.hypot(sx - x, sy - y) < 3.5:
                return "on_a_fixed_star"
    if total < 6.0 * 1.15:
        return "moves_less_than_3_tolerances"
    return "unexplained"


def mover_span(case, c):
    return c["motion"]["duration_s"]


def mover(xi0, eta0, rate, pa, amp, **kw):
    return dict(xi0=xi0, eta0=eta0, rate=rate, pa=pa, amp=amp, **kw)


def trial_case(name, seed, rate_px_per_frame, amp, **kw):
    """One mover crossing the field at `rate_px_per_frame` pixels per exposure."""
    c = Case(name, seed, **kw)
    step_h = (kw.get("step_s", 1800.0)) / 3600.0
    rate = rate_px_per_frame * SCALE / step_h
    pa = c.rng.uniform(0, 360)
    span = rate_px_per_frame * (c.n - 1) * SCALE
    sx, sy = math.sin(math.radians(pa)), math.cos(math.radians(pa))
    c.movers.append(mover(-0.5 * span * sx + c.rng.uniform(-20, 20), -0.5 * span * sy + c.rng.uniform(-20, 20), rate, pa, amp))
    return c


def make():
    OUT.mkdir(parents=True, exist_ok=True)
    expected = {}
    eph_dir = OUT
    # 1. clean
    c = trial_case("clean", 101, 6.0, 60.0)
    c.write(OUT / "clean")
    expected["clean"] = dict(files=[f"clean/clean_{k+1}.fits" for k in range(4)], candidates=1,
                             rate_arcsec_per_hour=c.movers[0]["rate"], position_angle_deg=c.movers[0]["pa"],
                             note="rate and direction within one pixel of position at each end: see rate_bound in measure")
    # 2. dither + hot pixel + hot column: the telescope moves in a straight line at a steady pace
    c = trial_case("dither", 102, 6.0, 60.0, offsets=[(0, 0), (11, 7), (22, 14), (33, 21)],
                   hot_pixels=[(120, 90, 600.0), (60, 200, 300.0)], hot_column=(40, 120.0, list(range(20, 240, 24))))
    c.write(OUT / "dither")
    expected["dither"] = dict(files=[f"dither/dither_{k+1}.fits" for k in range(4)], candidates=1, hot_pixels_in_candidates=0, pairs_of_exposures_apart="6 of 6",
                              rate_arcsec_per_hour=c.movers[0]["rate"], position_angle_deg=c.movers[0]["pa"],
                              note="the hot pixels (and a hot column) stay at the same sensor pixel while the pointing moves in a line at a steady pace: in the sky they would be tracks. They must be reported as fixed pixels, not as candidates")
    # 3. aligned: the same, without pointing changes -> the hot pixel is a fixed source of the sky
    c = trial_case("aligned", 200, 6.0, 60.0, hot_pixels=[(120, 90, 600.0)])
    c.write(OUT / "aligned")
    expected["aligned"] = dict(files=[f"aligned/aligned_{k+1}.fits" for k in range(4)], candidates=1,
                               sensor_defects_evaluated=False,
                               note="exposures with the same pointing: a fixed pixel cannot be told from a star; it is fixed, so it is not a candidate, and the report says that the sensor could not be told from the sky")
    # 4. gap: 5 exposures, the mover is not seen in the third
    c = trial_case("gap", 104, 5.0, 60.0, n=5)
    c.movers[0]["missing"] = (2,)
    c.write(OUT / "gap")
    expected["gap"] = dict(files=[f"gap/gap_{k+1}.fits" for k in range(5)], candidates=1, exposures_in_track=4, missing_exposure=3,
                           rate_arcsec_per_hour=c.movers[0]["rate"], position_angle_deg=c.movers[0]["pa"],
                           note="the third exposure has no mover: the track has 4 of 5 exposures and says why exposure 3 is missing, not that the object is absent")
    # 5. midnight and RA = 0
    c = trial_case("midnight_ra0", 200, 6.0, 60.0, crval=(0.01, 30.0), start=datetime(2026, 3, 14, 23, 20, 0, tzinfo=timezone.utc), step_s=1200.0)
    c.write(OUT / "midnight_ra0")
    expected["midnight_ra0"] = dict(files=[f"midnight_ra0/midnight_ra0_{k+1}.fits" for k in range(4)], candidates=1,
                                    rate_arcsec_per_hour=c.movers[0]["rate"], position_angle_deg=c.movers[0]["pa"],
                                    note="the field is at RA = 0 and the exposures cross 00:00 UTC (2026-03-14T23:20 to 2026-03-15T00:20)")
    # 6. a date is missing in one exposure of five: four dated ones
    c = trial_case("no_date", 106, 5.0, 60.0, n=5, no_date=(1,))
    c.write(OUT / "no_date")
    expected["no_date"] = dict(files=[f"no_date/no_date_{k+1}.fits" for k in range(5)], candidates=1, exposures_in_track=4, exit_code=2,
                               note="exposure 2 has no date: it is listed as not used for tracks, and the exit code is 2. With --times (simulated times) it is used: see times.csv")
    (OUT / "no_date" / "times.csv").write_text("file,utc\n" + f"no_date_2.fits,{(T0 + timedelta(seconds=1800)).strftime('%Y-%m-%dT%H:%M:%SZ')}\n")
    # 7. two movers that cross
    c = Case("crossing", 107)
    c.movers.append(mover(-60.0, -60.0, 120.0, 45.0, 60.0))
    c.movers.append(mover(-60.0, 60.0 - 0.0, 120.0, 135.0, 60.0))
    # they meet at the middle of the sequence
    c.write(OUT / "crossing")
    expected["crossing"] = dict(files=[f"crossing/crossing_{k+1}.fits" for k in range(4)], candidates=">=2", ambiguous="the two tracks meet in the middle exposures",
                                note="two movers cross: the candidates must not be given an identity (identity.status track_ambiguous or the sources are shared)")
    # 8. null field
    c = Case("null", 108)
    c.write(OUT / "null")
    expected["null"] = dict(files=[f"null/null_{k+1}.fits" for k in range(4)], candidates=0,
                            note="stars only: no candidate. 0 candidates means 'no track in these exposures', not that nothing moves")
    # 9. a mover that goes over a star in one exposure
    c = trial_case("over_star", 200, 6.0, 80.0)
    # put a faint star where the mover is in exposure 3
    ra, dec = c.mover_pixel_truth(c.movers[0], 2)
    c.stars.append((ra, dec, 12.0))
    c.write(OUT / "over_star")
    expected["over_star"] = dict(files=[f"over_star/over_star_{k+1}.fits" for k in range(4)], candidates=1, exposures_in_track=4,
                                 note="in exposure 3 the mover is on top of a faint fixed star; it is far brighter than the star, so it is not taken as that fixed source")
    # 10. satellite with a topocentric ephemeris: simulated, a straight line at 900 arcsec/hour
    c = trial_case("satellite", 110, 6.0, 60.0, step_s=120.0, exposure=10.0)
    m = c.movers[0]
    m["rate"] = 900.0
    span = m["rate"] * (3 * 120.0) / 3600.0
    sx, sy = math.sin(math.radians(m["pa"])), math.cos(math.radians(m["pa"]))
    m["xi0"], m["eta0"] = -0.5 * span * sx, -0.5 * span * sy
    c.write(OUT / "satellite")
    rows = ["# observer: mpc:568", "# kind: artificial_satellite",
            "# source: simulated by scripts/moving_controls.py as a straight line of the sky; NOT a real satellite",
            "name,utc,ra_deg,dec_deg"]
    wrong = ["# observer: geocentre", "# kind: artificial_satellite", "# source: simulated, same path but for the centre of the Earth", "name,utc,ra_deg,dec_deg"]
    other = ["# observer: mpc:568", "# kind: artificial_satellite", "# source: simulated, a different path", "name,utc,ra_deg,dec_deg"]
    for s in range(-60, 3 * 120 + 61, 30):
        t = c.t0 + timedelta(seconds=s)
        ra, dec = c.mover_sky(m, t)
        for lst, name, dd in ((rows, "SIM-SAT-A", 0.0), (wrong, "SIM-SAT-A", 0.0), (other, "SIM-SAT-B", 0.02)):
            lst.append(f"{name},{t.strftime('%Y-%m-%dT%H:%M:%SZ')},{ra:.8f},{dec + dd:.8f}")
    (OUT / "satellite" / "ephemeris_topocentric_568.csv").write_text("\n".join(rows) + "\n")
    (OUT / "satellite" / "ephemeris_geocentric_not_comparable.csv").write_text("\n".join(wrong) + "\n")
    (OUT / "satellite" / "ephemeris_other_path.csv").write_text("\n".join(other) + "\n")
    expected["satellite"] = dict(files=[f"satellite/satellite_{k+1}.fits" for k in range(4)], candidates=1,
                                 with_ephemeris_topocentric_568="identity matched: SIM-SAT-A (an artificial satellite), because the ephemeris states observer mpc:568 as the image does; the text names the file and its own source line (simulated) and does not call the data published. Largest separation 0.03 arcsec",
                                 with_ephemeris_geocentric_not_comparable="not evaluable: the direction of a satellite depends on the observer; identity not_evaluated",
                                 with_ephemeris_other_path="no identity (no body in the data follows the track)",
                                 note="the image header says OBSCODE 568. The satellite is simulated: see the first lines of each ephemeris. The track has 3 of 4 exposures: in exposure 2 the satellite lies over a fixed star, the nearest source is taken for that star, and `missing` says so (a limit, not an absence). Changing `# observer:` of the topocentric file to unknown or geocentre gives not_evaluable (a satellite is never compared from another place)")
    (OUT / "EXPECTED.json").write_text(json.dumps(expected, indent=2) + "\n")
    lines = ["# Expected results of the control set", "",
             "Made by `scripts/moving_controls.py` with fixed seeds; every exposure is simulated (Gaussian stars on noise, 1 arcsec/pixel, 256 x 256).",
             "Dates are written by the script (UTC, middle of the exposure = DATE-OBS + EXPTIME/2).", ""]
    for name, e in expected.items():
        lines.append(f"## {name}")
        lines.append(f"Run: `astrocrab moving {' '.join(e['files'])} --json`")
        for k, v in e.items():
            if k not in ("files", "note"):
                lines.append(f"- {k}: {v}")
        lines.append(f"- {e['note']}")
        lines.append("")
    (OUT / "EXPECTED.md").write_text("\n".join(lines))
    print(f"control set written to {OUT}")


def rms_line(points):
    """Residual rms of points (t, x, y) about a straight line: 0 for a perfect track."""
    n = len(points)
    tm = sum(p[0] for p in points) / n
    stt = sum((p[0] - tm) ** 2 for p in points)
    out = 0.0
    for axis in (1, 2):
        m = sum(p[axis] for p in points) / n
        v = sum((p[0] - tm) * (p[axis] - m) for p in points) / stt
        out += sum((p[axis] - m - v * (p[0] - tm)) ** 2 for p in points)
    return math.sqrt(out / n)


def measure():
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)
    results = {"simulated": "every exposure; see the docstring", "tables": {}}
    # A. recall of injected movers: rate (pixels per exposure) x brightness
    rows = []
    errs = []
    for rate in (2.0, 5.0, 12.0, 30.0, 60.0):
        for amp in (6.0, 10.0, 25.0, 80.0):
            found = tot = 0
            fp = 0
            causes = {}
            for seed in range(10):
                c = trial_case("t", 1000 * int(rate) + 10 * int(amp) + seed, rate, amp, size=256, stars=30)
                files = c.write(WORK / "a")
                code, v, _ = run(files + ["--control-trials", "0", "--max-rate", str(max(300.0, rate * 2 * 3600 / 1800.0 * 1.0))])
                tot += 1
                j = judge(c, v, c.movers[0])
                if j:
                    found += 1
                    errs.append((rate, amp, j))
                else:
                    cause = miss_cause(c, c.movers[0])
                    causes[cause] = causes.get(cause, 0) + 1
                fp += len(v.get("candidates", [])) - (1 if j else 0)
            rows.append(dict(pixels_per_exposure=rate, peak_snr=amp, recalled=found, of=tot, other_candidates=fp, misses_by_cause=causes))
    results["tables"]["recall"] = rows
    ok = [e for e in errs]
    within_rate = sum(1 for r, a, e in ok if abs(e["rate_error"]) <= e["rate_bound"])
    within_pa = sum(1 for r, a, e in ok if e["pa_error"] <= e["pa_bound"] + 0.01)
    results["tables"]["recovered_motion"] = dict(
        runs=len(ok), rate_within_one_pixel_per_end=within_rate, direction_within_one_pixel_per_end=within_pa,
        largest_rate_error_arcsec_per_hour=max(abs(e["rate_error"]) for _, _, e in ok),
        median_rate_error_over_bound=statistics.median(abs(e["rate_error"]) / e["rate_bound"] for _, _, e in ok),
        largest_pa_error_deg=max(e["pa_error"] for _, _, e in ok))
    # B. null fields at the default settings and with the rate limited
    nulls = []
    total = 0
    for seed in range(60):
        c = Case("n", 5000 + seed, stars=40)
        files = c.write(WORK / "b")
        code, v, _ = run(files + ["--control-trials", "0"])
        nulls.append(len(v.get("candidates", [])))
        total += 1
    results["tables"]["null_fields_default"] = dict(fields=total, candidates_total=sum(nulls), fields_with_a_candidate=sum(1 for x in nulls if x))
    # C. dither + hot pixels (trap) with a mover
    trap = dict(fields=0, mover_found=0, hot_in_track=0, fixed_pixels_reported=0, hot_pixels_injected=0, would_be_perfect_track_rms_arcsec=[])
    for seed in range(30):
        off = [(0, 0), (11, 7), (22, 14), (33, 21)] if seed % 2 == 0 else [(0, 0), (-9, 13), (-18, 26), (-27, 39)]
        hot = [(100 + 7 * seed, 80 + 5 * seed, 500.0), (50 + seed, 190 - 3 * seed, 250.0)]
        c = trial_case("c", 7000 + seed, 6.0, 40.0, offsets=off, hot_pixels=hot)
        files = c.write(WORK / "c")
        code, v, _ = run(files + ["--control-trials", "0"])
        trap["fields"] += 1
        trap["hot_pixels_injected"] += len(hot)
        found = judge(c, v, c.movers[0])
        trap["mover_found"] += 1 if found else 0
        if not found:
            trap.setdefault("missed_causes", {})
            cause = miss_cause(c, c.movers[0])
            trap["missed_causes"][cause] = trap["missed_causes"].get(cause, 0) + 1
        # a hot pixel in sky coordinates: where would it be seen, as a line?
        for hx, hy, _ in hot:
            pts = []
            for k in range(c.n):
                ra, dec = c.tan_of(k).to_sky(hx, hy)
                xi, eta = c.base.sky_to_offsets(ra, dec)
                pts.append(((c.times[k] - c.t0).total_seconds(), xi, eta))
            trap["would_be_perfect_track_rms_arcsec"].append(rms_line(pts))
        for cand in v.get("candidates", []):
            for d in cand["detections"]:
                for hx, hy, _ in hot:
                    if abs(d["x"] - hx) < 2 and abs(d["y"] - hy) < 2:
                        trap["hot_in_track"] += 1
        trap["fixed_pixels_reported"] += sum(1 for i in v.get("sensor_defects", {}).get("items", []) if i["kind"] == "fixed_pixel")
    trap["would_be_perfect_track_rms_arcsec"] = max(trap["would_be_perfect_track_rms_arcsec"])
    results["tables"]["telescope_moves_with_hot_pixels"] = trap
    # D. time
    c = trial_case("d", 9000, 6.0, 40.0, size=1024, stars=400)
    files = c.write(WORK / "d")
    times = []
    for _ in range(3):
        times.append(run(files + ["--control-trials", "0"])[2])
    results["tables"]["time_1024x1024_4_exposures_s"] = statistics.median(times)
    shutil.rmtree(WORK, ignore_errors=True)
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT.parent / "moving-controls.json").write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(results, indent=2))


if MODE == "make":
    make()
elif MODE == "measure":
    measure()
else:
    sys.exit("usage: moving_controls.py BINARY make|measure [OUTDIR]")
