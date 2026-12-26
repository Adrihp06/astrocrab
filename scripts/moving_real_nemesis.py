#!/usr/bin/env python3
"""A real control of `astrocrab moving`: the asteroid 128 Nemesis in four WISE W2 frames of 2019-02-02 and 03.

  moving_real_nemesis.py BINARY [OUTDIR]

The example is the one of the IRSA tutorial on MOST (https://caltech-ipac.github.io/irsa-tutorials/most-queries/): the
frames are public WISE Level 1b images from IRSA (4 files of 4 MB), and the positions of the asteroid at the middle of each
frame are the ones that the tutorial lists. They are written here as an ephemeris file, as the tutorial gives them (it
does not say which observer they are computed for, and the file says "unknown").

Checks (exit 0 if all pass): the four files have the expected SHA-256; `moving` finds one candidate with
`--min-frames 4`; its rate and direction agree with those of the tutorial's positions within the errors that the
fit gives and 1 arcsecond of position at each end; the four positions agree with the tutorial within 0.5 arcsecond (measured: 0.24 to 0.32, mostly a constant offset across the track; the scatter about the
line is 0.17); the
identity is `positionally_compatible` with the table, not `matched`, because the tutorial does not say for which observer its
positions are computed (the file says "unknown"); the chance control finds nothing. The Solar System services are also
asked, and what they answer is only reported: SkyBoT does not know WISE as an observer, and JPL's SB-ident takes only
codes of the ground or a state vector of the spacecraft, so both are expected to fail (the failure is the result).

Data and results live in OUTDIR (default ~/.cache/astrocrab-work/stage-4/controls/real); nothing is written elsewhere."""
import hashlib, json, math, subprocess, sys, urllib.request
from pathlib import Path
import os
WORKBASE = Path(os.environ.get("ASTROCRAB_WORK", Path.home() / ".cache/astrocrab-work"))

BINARY = sys.argv[1]
OUT = Path(sys.argv[2]) if len(sys.argv) > 2 else WORKBASE / "stage-4/controls/real"
BASE = "https://irsa.ipac.caltech.edu/ibe/data/wise/merge/merge_p1bm_frm"
FRAMES = [  # path, sha256, UTC at the middle of the frame and RA, Dec of 128 Nemesis, as the tutorial lists them
    ("9r/02659r/140/02659r140-w2-int-1b.fits", "a21cc4408ee89d63d3d8b41cdb4159fc9485e1743da7507ae004e18d729b2d5d", "2019-02-02T16:24:21.521Z", 64.046492, 22.784342),
    ("3r/02663r/141/02663r141-w2-int-1b.fits", "46f41d9f2e452cd2c434777cd9e8d974018e98544ea3b5bc857769e7df5a70f7", "2019-02-02T19:32:51.590Z", 64.060583, 22.789849),
    ("7r/02667r/141/02667r141-w2-int-1b.fits", "43382856be465f64db4de46d65e49f2c1c669ab51d818653a3a39b9eaf24eba8", "2019-02-02T22:41:21.659Z", 64.074788, 22.795367),
    ("1r/02671r/140/02671r140-w2-int-1b.fits", "9aa9ef29078ee3907c0b4c3c88ccc1826d6d4376e048125781c5d48f83c7eec5", "2019-02-03T01:49:40.728Z", 64.089092, 22.800905),
]


def sha256(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def sep(a, b):
    d = math.radians
    x = (d(a[0] - b[0])) * math.cos(d((a[1] + b[1]) / 2))
    return math.hypot(math.degrees(x), a[1] - b[1]) * 3600.0


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    files = []
    for path, want, *_ in FRAMES:
        f = OUT / path.rsplit("/", 1)[1]
        if not f.exists():
            with urllib.request.urlopen(f"{BASE}/{path}", timeout=120) as r:
                tmp = f.with_suffix(".part")
                tmp.write_bytes(r.read())
                tmp.rename(f)
        got = sha256(f)
        if got != want:
            sys.exit(f"{f.name}: SHA-256 {got} is not the expected {want}: the archive has changed it")
        files.append(str(f))
    eph = OUT / "nemesis_most_reference.csv"
    eph.write_text("# observer: unknown\n# kind: minor_body\n# source: IRSA MOST tutorial, 128 Nemesis in WISE W2 frames (positions at the frame mid-time as the tutorial lists them; observer not stated)\n"
                   "name,utc,ra_deg,dec_deg\n" + "".join(f"128 Nemesis,{t},{ra},{dec}\n" for _, _, t, ra, dec in FRAMES))
    cmd = [BINARY, "moving", *files, "--observatory", "C51", "--max-rate", "100", "--min-frames", "4", "--ephemeris", str(eph), "--online",
           "--candidates", str(OUT / "nemesis_candidates.csv"), "--animation", str(OUT / "nemesis_check.gif"), "--animation-candidate", "1",
           "--report", str(OUT / "nemesis_report.json"), "--json"]
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=900)
    v = json.loads(r.stdout)
    c = v["candidates"]
    checks = {}
    checks["exit code 2 (services failed, reported) or 0"] = r.returncode in (0, 2)
    checks["one candidate"] = len(c) == 1
    cand = c[0]
    m = cand["motion"]
    # the truth from the tutorial: straight line through its positions, by least squares in time
    from datetime import datetime
    t = [datetime.fromisoformat(x[2].replace("Z", "+00:00")).timestamp() for x in FRAMES]
    xs = [(x[3] - FRAMES[0][3]) * math.cos(math.radians(22.79)) * 3600 for x in FRAMES]
    ys = [(x[4] - FRAMES[0][4]) * 3600 for x in FRAMES]
    tm = sum(t) / 4
    stt = sum((a - tm) ** 2 for a in t)
    vx = sum((a - tm) * (b - sum(xs) / 4) for a, b in zip(t, xs)) / stt * 3600
    vy = sum((a - tm) * (b - sum(ys) / 4) for a, b in zip(t, ys)) / stt * 3600
    rate, pa = math.hypot(vx, vy), math.degrees(math.atan2(vx, vy)) % 360
    span = t[-1] - t[0]
    bound = 2.0 / (span / 3600.0)
    checks[f"rate {m['rate_arcsec_per_hour']:.3f} vs tutorial {rate:.3f} arcsec/hour within {bound:.3f}"] = abs(m["rate_arcsec_per_hour"] - rate) <= bound
    checks[f"direction {m['position_angle_deg']:.2f} vs tutorial {pa:.2f} deg"] = abs(m["position_angle_deg"] - pa) <= math.degrees(math.atan2(bound, rate))
    worst = max(sep((d["ra_deg"], d["dec_deg"]), (f[3], f[4])) for d, f in zip(cand["detections"], FRAMES))
    seps = [sep((d["ra_deg"], d["dec_deg"]), (f[3], f[4])) for d, f in zip(cand["detections"], FRAMES)]
    print("separation from the tutorial table, arcsec:", [round(x, 3) for x in seps], "fit rms:", cand["fit"]["rms_arcsec"])
    checks[f"positions within 0.5 arcsec of the tutorial (worst {worst:.2f})"] = worst <= 0.5 and len(cand["detections"]) == 4
    checks["identity positionally_compatible (observer of the table not stated), citing the file"] = cand["identity"]["status"] == "positionally_compatible" and cand["identity"]["citations"] == [str(eph)]
    checks["chance control found nothing"] = v["chance_control"]["tracks_per_trial"] == [0, 0, 0]
    checks["the services' failure is reported, not hidden"] = any("did not answer" in x for x in v["incomplete"])
    for k, ok in checks.items():
        print(("PASS " if ok else "FAIL ") + k)
    print(json.dumps({"candidate": m, "identity": cand["identity"]["status"], "services": v["known_data"]["services"],
                      "service_answers": cand["known_data"]["service_answers"][:2]}, indent=1)[:1500])
    sys.exit(0 if all(checks.values()) else 1)


main()
