#!/usr/bin/env python3
"""Times `astrocrab annotate` and, if Gnuastro's `astmatch` can be run, compares the pairing step with it.

  annotate_benchmark.py BINARY [RUNS] [GNUASTRO_ROOT]

* End to end: `annotate --offline` with every export, on three images (256 x 256, 1024 x 1024, 3072 x 3080), median of
  RUNS runs after a warm-up, with the time of each step (`--verbose`) and the peak memory.
* Pairing against Gnuastro: the detections of the 3072 x 3080 image (saved with `detect`) and a catalogue of 300000
  objects (a share of them jittered copies of the detections, the rest at random places of the field) are paired by
  `annotate --detections --catalogue` and by `astmatch --aperture`. Both get the same two tables, with the same threads
  (all, and one). The whole processes are timed from outside and their peak memory taken, and the pairs are compared.
  The cost of what astmatch does not do (measuring the detections, drawing, writing every file) is reported apart.
  GNUASTRO_ROOT is a folder where the official Debian packages of Gnuastro were unpacked with `dpkg-deb -x` (nothing is
  installed): `usr/bin/astmatch` and its libraries under `usr/lib/x86_64-linux-gnu`. Without it, or without `astmatch`
  in the PATH, the comparison is not made and the output says so.

Work files live in ~/.cache/astrocrab-work/stage-2/bench and are removed at the end."""
import array, csv, io, json, math, os, random, shutil, statistics, subprocess, sys, time
from pathlib import Path
WORKBASE = Path(os.environ.get("ASTROCRAB_WORK", Path.home() / ".cache/astrocrab-work"))

HERE = Path(__file__).resolve().parent.parent
BINARY = sys.argv[1]
RUNS = int(sys.argv[2]) if len(sys.argv) > 2 else 7
ROOT = Path(sys.argv[3]) if len(sys.argv) > 3 else None
WORK = WORKBASE / "stage-2/bench"
CD = 1e-4


def synthetic(path, width, height, seed=1):
    """Noise around 100, a TAN WCS (0.36 arcsec per pixel) and a star every 97 x 89 pixels, as in identify_benchmark."""
    rng = random.Random(seed)
    pixels = array.array("f", (100.0 + rng.gauss(0.0, 1.0) for _ in range(width * height)))
    sigma = 1.8
    for cy in range(45, height - 20, 89):
        for cx in range(50, width - 20, 97):
            amp = 150.0 + 100.0 * rng.random()
            for y in range(cy - 9, cy + 10):
                for x in range(cx - 9, cx + 10):
                    pixels[y * width + x] += amp * math.exp(-((x + 1 - cx - 0.3) ** 2 + (y + 1 - cy - 0.6) ** 2) / (2 * sigma**2))
    if sys.byteorder == "little":
        pixels.byteswap()
    cards = ["SIMPLE  =                    T", "BITPIX  =                  -32", "NAXIS   =                    2",
             f"NAXIS1  = {width:>20}", f"NAXIS2  = {height:>20}", "CTYPE1  =           'RA---TAN'",
             "CTYPE2  =           'DEC--TAN'", "CRVAL1  =                150.0", "CRVAL2  =                  2.0",
             f"CRPIX1  = {width / 2 + 0.5:>20}", f"CRPIX2  = {height / 2 + 0.5:>20}", f"CD1_1   = {-CD:>20}",
             "CD1_2   =                  0.0", "CD2_1   =                  0.0", f"CD2_2   = {CD:>20}", "END"]
    head = "".join(f"{c:<80}" for c in cards).encode()
    head += b" " * (-len(head) % 2880)
    data = pixels.tobytes()
    path.write_bytes(head + data + b"\0" * (-len(data) % 2880))


def to_sky(x, y, width, height):
    """TAN, our own formulas: the pixel to RA and Dec in degrees."""
    xi = math.radians(-CD * (x - (width / 2 + 0.5)))
    eta = math.radians(CD * (y - (height / 2 + 0.5)))
    a0, d0 = math.radians(150.0), math.radians(2.0)
    rho = math.hypot(xi, eta)
    c = math.atan(rho)
    dec = math.asin(math.cos(c) * math.sin(d0) + (eta * math.sin(c) * math.cos(d0) / rho if rho else 0.0))
    ra = a0 + math.atan2(xi * math.sin(c), rho * math.cos(d0) * math.cos(c) - eta * math.sin(d0) * math.sin(c))
    return math.degrees(ra) % 360.0, math.degrees(dec)


def run(args, **kw):
    return subprocess.run(args, capture_output=True, text=True, cwd=HERE, **kw)


def once(image, extra=()):
    start = time.perf_counter()
    out = run([BINARY, "--verbose", "annotate", str(image), "--offline", *extra])
    seconds = time.perf_counter() - start
    if out.returncode:
        raise SystemExit(out.stderr)
    steps = {}
    for line in out.stderr.splitlines():
        parts = line.rsplit(None, 2)
        if len(parts) == 3 and parts[2] == "ms":
            steps[parts[0].strip()] = float(parts[1])
    return seconds, steps


def peak_mb(args):
    probe = subprocess.run(
        [sys.executable, "-I", "-c",
         "import os,subprocess,sys;c=subprocess.Popen(sys.argv[1:],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL);"
         "_,_,u=os.wait4(c.pid,0);sys.stderr.write(str(u.ru_maxrss))", *args],
        capture_output=True, cwd=HERE)
    return round(int(probe.stderr) / 1024, 1)


def gnuastro():
    """(command prefix, environment) to run astmatch, or None with the reason."""
    from shutil import which
    if which("astmatch"):
        return ["astmatch"], dict(os.environ), "astmatch in the PATH"
    if ROOT and (ROOT / "usr/bin/astmatch").exists():
        env = dict(os.environ)
        env["LD_LIBRARY_PATH"] = str(ROOT / "usr/lib/x86_64-linux-gnu") + ":" + env.get("LD_LIBRARY_PATH", "")
        return [str(ROOT / "usr/bin/astmatch")], env, f"astmatch from the unpacked official package in {ROOT}"
    return None


def rss_mb(args, env=None):
    """Peak resident memory of a whole process, in MB."""
    probe = subprocess.run(
        [sys.executable, "-I", "-c",
         "import os,subprocess,sys;c=subprocess.Popen(sys.argv[1:],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,cwd=os.environ['BENCH_CWD']);"
         "_,_,u=os.wait4(c.pid,0);sys.stderr.write(str(u.ru_maxrss))", *args],
        capture_output=True, cwd=HERE, env={**(env or os.environ), "BENCH_CWD": str(WORK)})
    return round(int(probe.stderr) / 1024, 1)


def pairing_vs_gnuastro(image, width, height, runs):
    """The same two tables, read and paired by both, whole process by whole process.

    Gnuastro: `astmatch DET CAT` (two text tables with Gnuastro's column headers) writing the pairs. annotate: the image
    (for its WCS only: the pixels are not read), the detections saved by `detect` and the same catalogue as CSV, writing
    the table of the detections and ambiguities (`--show detection,ambiguous`). The detection of the image and the
    drawing, which astmatch does not do, are timed apart."""
    g = gnuastro()
    if g is None:
        return {"compared": False, "why": "no astmatch in the PATH and no GNUASTRO_ROOT given: nothing was installed and nothing was compared"}
    cmd, env, how = g
    version = subprocess.run([*cmd, "--version"], capture_output=True, text=True, env=env).stdout.splitlines()[0]
    det_text = run([BINARY, "detect", str(image)]).stdout
    (WORK / "det.csv").write_text(det_text)
    det = list(csv.DictReader(io.StringIO(det_text)))
    rng = random.Random(5)
    radius = 1.0  # arcseconds
    cats = []  # (ra, dec)
    for d in det:
        if rng.random() < 0.7:
            cats.append((float(d["ra"]) + rng.gauss(0, 0.2) / 3600 / 1.0, float(d["dec"]) + rng.gauss(0, 0.2) / 3600))
    jittered = len(cats)
    while len(cats) < 300000:
        cats.append(to_sky(rng.uniform(1, width), rng.uniform(1, height), width, height))
    head = "# Column 1: ra [deg, f64, RA]\n# Column 2: dec [deg, f64, Dec]\n# Column 3: id [none, i64, id]\n"
    (WORK / "det.txt").write_text(head + "".join(f"{d['ra']} {d['dec']} {n + 1}\n" for n, d in enumerate(det)))
    (WORK / "cat.txt").write_text(head + "".join(f"{a:.8f} {b:.8f} {n + 1}\n" for n, (a, b) in enumerate(cats)))
    with open(WORK / "cat.csv", "w") as f:
        f.write("name,ra,dec\n" + "".join(f"c{n + 1},{a:.8f},{b:.8f}\n" for n, (a, b) in enumerate(cats)))

    def gnu_args(threads):
        # Aperture in the units of the columns (degrees), planar: at Dec 2 degrees that differs from the sphere by 0.06%.
        return [*cmd, str(WORK / "det.txt"), str(WORK / "cat.txt"), "--ccol1=ra,dec", "--ccol2=ra,dec", "--searchin=name",
                "--kdtree=internal", "--minmapsize=1000000000", "--quietmmap", "--tableformat=txt", f"--numthreads={threads}",
                f"--aperture={radius / 3600}", "--outcols=a3,b3", "--quiet", "-o", str(WORK / "gnu.txt")]

    def our_args(threads, extra=("--show", "detection,ambiguous", "--csv", str(WORK / "ours.csv"))):
        return [BINARY, "--verbose", "annotate", str(image), "--detections", str(WORK / "det.csv"), "--catalogue", str(WORK / "cat.csv"),
                "--match-radius", str(radius), "--threads", str(threads), "--limit", "0", *extra]

    def timed(args, environ=None):
        start = time.perf_counter()
        out = subprocess.run(args, capture_output=True, text=True, env=environ, cwd=WORK)
        seconds = time.perf_counter() - start
        if out.returncode:
            raise SystemExit(out.stderr)
        steps = {}
        for line in out.stderr.splitlines():
            parts = line.rsplit(None, 2)
            if len(parts) == 3 and parts[2] == "ms":
                steps[parts[0].strip()] = float(parts[1])
        return seconds, steps

    result = {"compared": True, "gnuastro": version, "how": how, "detections": len(det), "catalogue_objects": len(cats),
              "jittered_copies_of_detections": jittered, "aperture_arcsec": radius, "runs": runs, "by_threads": {}}
    for threads in (os.cpu_count(), 1):
        timed(gnu_args(threads), env); timed(our_args(threads))
        gt = [timed(gnu_args(threads), env)[0] for _ in range(runs)]
        ot = [timed(our_args(threads)) for _ in range(runs)]
        result["by_threads"][str(threads)] = {
            "threads": threads,
            "gnuastro_whole_process_median_ms": round(statistics.median(gt) * 1000, 1),
            "gnuastro_min_ms": round(min(gt) * 1000, 1),
            "gnuastro_peak_mb": rss_mb(gnu_args(threads), env),
            "annotate_whole_process_median_ms": round(statistics.median(o[0] for o in ot) * 1000, 1),
            "annotate_min_ms": round(min(o[0] for o in ot) * 1000, 1),
            "annotate_peak_mb": rss_mb(our_args(threads)),
            "annotate_steps_median_ms": {k: round(statistics.median(o[1].get(k, 0.0) for o in ot), 1) for k in ot[0][1]},
        }
        result["by_threads"][str(threads)]["annotate_faster"] = (
            result["by_threads"][str(threads)]["annotate_whole_process_median_ms"]
            < result["by_threads"][str(threads)]["gnuastro_whole_process_median_ms"])
    # The pairs (last runs, all threads)
    timed(gnu_args(os.cpu_count()), env); timed(our_args(os.cpu_count()))
    gnu = set()
    for line in (WORK / "gnu.txt").read_text().splitlines():
        if line and not line.startswith("#"):
            a, b = line.split()[:2]
            gnu.add((int(float(a)), int(float(b))))
    rows = list(csv.DictReader(open(WORK / "ours.csv")))
    mine, groups = set(), []
    for r in rows:
        if r["class"] == "detection" and r["match_name"]:
            mine.add((int(r["name"][1:]), int(r["match_name"][1:])))
        if r["class"] == "ambiguous" and r["name"].startswith("d") and r["group_members"]:
            groups.append({m for m in r["group_members"].split("|")})
    explained = {p for p in gnu - mine if any(f"d{p[0]}" in g and f"c{p[1]}" in g for g in groups)}
    result.update({
        "pairs_gnuastro": len(gnu), "pairs_annotate_one_to_one": len(mine), "pairs_in_both": len(gnu & mine),
        "pairs_only_annotate": len(mine - gnu), "pairs_only_gnuastro": len(gnu - mine),
        "of_those_with_both_members_in_one_ambiguity_group_of_annotate": len(explained),
        "equivalent": mine <= gnu and (gnu - mine) == explained,
        "equivalent_means": "every one-to-one pair of annotate is a pair of astmatch, and every other pair of astmatch is "
                            "kept by annotate as two or more marks of one ambiguity group (it refuses to choose among them)",
    })
    # What astmatch does not do
    full = lambda extra: statistics.median(timed(our_args(os.cpu_count(), extra))[0] for _ in range(max(3, runs // 2))) * 1000
    detect_ours = [timed([BINARY, "--verbose", "annotate", str(image), "--catalogue", str(WORK / "cat.csv"), "--match-radius", str(radius),
                          "--show", "detection,ambiguous", "--limit", "0", "--csv", str(WORK / "ours2.csv")])[0] for _ in range(runs)]
    result["not_done_by_astmatch_ms"] = {
        "annotate_measuring_the_detections_itself_instead_of_reading_them": round(statistics.median(detect_ours) * 1000, 1),
        "detect_alone_whole_process": round(statistics.median(timed([BINARY, "detect", str(image)])[0] for _ in range(runs)) * 1000, 1),
        "annotate_with_every_catalogue_only_mark_and_all_files_png_svg_csv_siril_ds9_json": round(full((
            "--png", str(WORK / "all.png"), "--svg", str(WORK / "all.svg"), "--csv", str(WORK / "all.csv"),
            "--siril", str(WORK / "all.siril.csv"), "--ds9", str(WORK / "all.reg"), "--report", str(WORK / "all.json"))), 1),
    }
    result["method"] = ("the same two tables for both, whole processes timed from outside (start, reading, pairing, writing); "
                        "median of the runs after one warm-up; the same threads for both; peak memory by wait4. astmatch uses "
                        "no WCS and annotate has to read the FITS header, build the projection and place every catalogue "
                        "object in the image: that is inherent to annotate and is inside its time")
    return result


shutil.rmtree(WORK, ignore_errors=True)
WORK.mkdir(parents=True, exist_ok=True)
try:
    synthetic(WORK / "synthetic-1024.fits", 1024, 1024)
    synthetic(WORK / "synthetic-3072.fits", 3072, 3080)
    cases = [("site/sky.fits", "256 x 256"), (WORK / "synthetic-1024.fits", "1024 x 1024"), (WORK / "synthetic-3072.fits", "3072 x 3080")]
    out = []
    for image, size in cases:
        extra = ["--format", "csv", "--limit", "0", "--png", str(WORK / "o.png"), "--svg", str(WORK / "o.svg"), "--csv", str(WORK / "o.csv"),
                 "--siril", str(WORK / "o.siril.csv"), "--ds9", str(WORK / "o.reg"), "--report", str(WORK / "o.json")]
        once(HERE / image if str(image).startswith("site") else image, extra)
        runs = [once(HERE / image if str(image).startswith("site") else image, extra) for _ in range(RUNS)]
        steps = {k: round(statistics.median(r[1][k] for r in runs), 1) for k in runs[0][1]}
        out.append({"image": str(image).replace(str(WORK) + "/", ""), "size": size, "runs": RUNS,
                    "median_s": round(statistics.median(r[0] for r in runs), 3), "min_s": round(min(r[0] for r in runs), 3),
                    "max_s": round(max(r[0] for r in runs), 3), "steps_ms": steps,
                    "peak_mb": peak_mb([BINARY, "annotate", str(HERE / image) if str(image).startswith("site") else str(image), "--offline", "--format", "csv", "--limit", "0", "--png", str(WORK / "p.png"), "--svg", str(WORK / "p.svg")])})
    result = {"binary": BINARY, "cpus": os.cpu_count(), "end_to_end_offline_all_exports": out,
              "pairing_against_gnuastro": pairing_vs_gnuastro(WORK / "synthetic-3072.fits", 3072, 3080, RUNS)}
    print(json.dumps(result, indent=1))
finally:
    shutil.rmtree(WORK, ignore_errors=True)
