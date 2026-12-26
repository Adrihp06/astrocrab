#!/usr/bin/env python3
"""Driver of the readers study (docs/readers.md): runs every reader on every case and writes machine-readable results.

Python 3.9+ with numpy. Nothing here is needed to build or use Astrocrab. The readers are separate programs (see
`scripts/readers/README.md`) that all speak the same protocol:

    RUNNER FILE HDU OP DTYPE REPS WARMUP THREADS [PLANE|-] [DUMP]      -> one JSON line

Sub-commands (all take --work DIR, the folder with `data/manifest.json` and `bin/`):
    env      write the environment (machine, versions)
    verify   one read of every case by every reader, all pixels compared with the independent truth  -> verify.csv
    speed    in-process timing: interleaved rounds, several repetitions per round                      -> speed.csv
    memory   peak resident memory of one isolated process per reader and case                          -> memory.csv
    process  wall time of a whole process (start-up included) that reads one image                     -> process.csv
    cli      the effective path of the Astrocrab command line (`detect -v` and the "reading" step)     -> cli.csv
    report   tables in Markdown from the CSV files
"""
import argparse
import csv
import json
import os
import platform
import random
import statistics
import subprocess
import sys
import time

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import fitsref as F  # noqa: E402


# ------------------------------------------------------------------------------------------------ the readers
def engines(w):
    """name -> dict(cmd=[...], env={...}, family, independent, kind, note). `cmd` gets FILE HDU ... appended."""
    py = os.path.join(w, "venv", "bin", "python")
    gr = os.path.join(w, "gnuastro-root", "usr", "lib", "x86_64-linux-gnu")
    rust = os.path.join(w, "bin", "readers-harness")
    nom = ":".join(os.path.join(w, "dl", j) for j in ["nomtam.jar", "commons-compress-1.28.0.jar", "commons-io-2.20.0.jar", "commons-lang3-3.19.0.jar"])
    one = {"OMP_NUM_THREADS": "1", "OPENBLAS_NUM_THREADS": "1", "MKL_NUM_THREADS": "1", "RAYON_NUM_THREADS": "1", "GOMAXPROCS": "1"}
    E = {}

    def add(name, cmd, env=None, **kw):
        E[name] = dict(cmd=cmd, env=env or {}, **kw)

    # arguments after the executable differ: Rust takes the engine first, Python too; C, Java and Go do not.
    add("crabfits-1t", [rust, "crabfits"], one, threads=1, family="crabfits", independent=True, lang="Rust", kind="library", arg_threads=1)
    add("crabfits-4t", [rust, "crabfits"], one, threads=4, family="crabfits", independent=True, lang="Rust", kind="library", arg_threads=4)
    add("crabfits-all", [rust, "crabfits"], one, threads=16, family="crabfits", independent=True, lang="Rust", kind="library", arg_threads=0)
    add("cfitsio", [os.path.join(w, "bin", "cfitsio_runner")], one, threads=1, family="CFITSIO", independent=True, lang="C", kind="library", arg_threads=1)
    add("cfitsio-debian", [os.path.join(w, "bin", "cfitsio_debian_runner")], dict(one, LD_LIBRARY_PATH=gr), threads=1, family="CFITSIO", independent=False, lang="C", kind="library", arg_threads=1)
    add("gnuastro-lib", [os.path.join(w, "bin", "gnuastro_runner")], dict(one, LD_LIBRARY_PATH=gr), threads=1, family="CFITSIO", independent=False, lang="C", kind="library (wrapper of CFITSIO)", arg_threads=1)
    add("astropy", [py, "-I", os.path.join(HERE, "py_runner.py"), "astropy"], one, threads=1, family="astropy", independent=True, lang="Python", kind="library", arg_threads=1)
    add("astropy-nomemmap", [py, "-I", os.path.join(HERE, "py_runner.py"), "astropy-nomemmap"], one, threads=1, family="astropy", independent=False, lang="Python", kind="library (same code, memmap off)", arg_threads=1)
    add("fitsio-py", [py, "-I", os.path.join(HERE, "py_runner.py"), "fitsio"], one, threads=1, family="CFITSIO", independent=False, lang="Python", kind="library (wrapper of CFITSIO 4.6.0)", arg_threads=1)
    add("fitsio-pure", [rust, "fitsio-pure"], one, threads=1, family="fitsio-pure", independent=True, lang="Rust", kind="library", arg_threads=1)
    add("fits-well-1t", [rust, "fits-well"], one, threads=1, family="fits-well", independent=True, lang="Rust", kind="library", arg_threads=1)
    add("fits-well-all", [rust, "fits-well"], {k: v for k, v in one.items() if k != "RAYON_NUM_THREADS"}, threads=16, family="fits-well", independent=False, lang="Rust", kind="library", arg_threads=0)
    add("fitsrs", [rust, "fitsrs"], one, threads=1, family="fitsrs", independent=True, lang="Rust", kind="library (stored numbers only)", arg_threads=1)
    add("nom-tam-fits", [os.path.join(w, "jdk", "bin", "java"), "-XX:+UseSerialGC", "-Xshare:auto", "-cp", os.path.join(w, "bin", "java2") + ":" + nom, "NomRunner"], one, threads=1, family="nom-tam-fits", independent=True, lang="Java", kind="library", arg_threads=None)
    add("wcstools", [os.path.join(w, "bin", "wcstools_runner")], one, threads=1, family="WCSTools", independent=True, lang="C", kind="library (stored numbers + BSCALE/BZERO, no BLANK)", arg_threads=1)
    add("astrogo-fitsio", [os.path.join(w, "bin", "gorunner")], one, threads=1, family="astrogo", independent=True, lang="Go", kind="library", arg_threads=None)
    return E


def run_engine(E, name, file, hdu, op, dtype, reps, warm, plane, dump=None, timeout=600):
    e = E[name]
    cmd = list(e["cmd"])
    args = [file, str(hdu), op, dtype, str(reps), str(warm)]
    if cmd[0].endswith("readers-harness"):
        # ENGINE FILE HDU OP DTYPE REPS WARMUP THREADS [PLANE] [DUMP]
        args = [file, str(hdu), op, dtype, str(reps), str(warm), str(e["arg_threads"]), "-" if plane is None else str(plane)] + ([dump] if dump else [])
    elif "py_runner.py" in " ".join(cmd):
        args += [str(e["arg_threads"]), "-" if plane is None else str(plane)] + ([dump] if dump else [])
    elif e["arg_threads"] is None:  # Java, Go: FILE HDU OP DTYPE REPS WARMUP [PLANE] [DUMP] (no thread argument)
        args += ["-" if plane is None else str(plane)] + ([dump] if dump else [])
    else:  # C: FILE HDU OP DTYPE REPS WARMUP THREADS [PLANE] [DUMP]
        args += [str(e["arg_threads"]), "-" if plane is None else str(plane)] + ([dump] if dump else [])
    env = dict(os.environ)
    env.update(e["env"])
    t = time.perf_counter()
    try:
        p = subprocess.run(cmd + args, capture_output=True, text=True, timeout=timeout, env=env)
    except subprocess.TimeoutExpired:
        return {"status": "error", "msg": "timeout"}, time.perf_counter() - t
    wall = time.perf_counter() - t
    line = [x for x in p.stdout.strip().splitlines() if x.startswith("{")]
    if not line:
        return {"status": "error", "msg": ("exit %s: %s" % (p.returncode, (p.stderr or p.stdout).strip().replace("\n", " ")[:300]))}, wall
    try:
        return json.loads(line[-1]), wall
    except json.JSONDecodeError as ex:
        return {"status": "error", "msg": "bad JSON: %s" % ex}, wall


# ------------------------------------------------------------------------------------------------ truth
class Truth:
    def __init__(self, w):
        self.w, self.cache = w, {}

    def of(self, c):
        key = c["id"]
        if key in self.cache:
            return self.cache[key]
        data = os.path.join(self.w, "data")
        if c["truth"]:
            t = np.fromfile(os.path.join(data, c["truth"]), dtype="<f8")
            nx, ny = c["shape_xy"]
            t = t.reshape(-1, ny, nx)
            t = t[c["plane"] or 0] if t.shape[0] > 1 else t[0]
        else:
            s = c["truth_src"]
            if s["mode"] == "plain":
                t = F.truth(os.path.join(data, s["file"]), s["hdu"], s["plane"])
            else:
                tmp = os.path.join(self.w, "out", "tmp_funpack.fits")
                if os.path.exists(tmp):
                    os.remove(tmp)
                env = dict(os.environ, LD_LIBRARY_PATH=os.path.join(self.w, "cfitsio", "lib"))
                subprocess.run([os.path.join(self.w, "cfitsio", "bin", "funpack"), "-O", tmp, os.path.join(data, s["file"])], check=True, env=env)
                t = F.truth(tmp)
                os.remove(tmp)
        self.cache = {key: t}  # one at a time: the large ones are 128 MB
        return t


def crop_of(a):
    ny, nx = a.shape[-2:]
    w, h = min(256, nx), min(256, ny)
    x0, y0 = (nx - w) // 2, (ny - h) // 2
    return a[..., y0:y0 + h, x0:x0 + w]


def ordered(x):
    """Floats as integers that keep their order, to count units in the last place."""
    i = x.view(np.int32 if x.dtype == np.float32 else np.int64).astype(np.int64)
    top = 0x7fffffff if x.dtype == np.float32 else 0x7fffffffffffffff
    return np.where(i < 0, -(i & top), i)


def compare(out, exp):
    """Pixel-by-pixel comparison of the output with the expected values of the same type."""
    out, exp = out.ravel(), exp.ravel()
    if out.size != exp.size:
        return dict(cls="wrong size", n_out=int(out.size), n_exp=int(exp.size), nbad=-1)
    no, ne = np.isnan(out), np.isnan(exp)
    nan_mis = int((no != ne).sum())
    same = (out == exp) | (no & ne)
    nbad = int((~same).sum())
    both = ~no & ~ne
    ulp = np.abs(ordered(out)[both] - ordered(exp)[both]) if both.any() else np.array([0])
    maxulp = int(ulp.max()) if ulp.size else 0
    with np.errstate(all="ignore"):
        d = np.abs(out.astype(np.float64) - exp.astype(np.float64))
        finite = both & np.isfinite(out) & np.isfinite(exp)
        maxabs = float(d[finite].max()) if finite.any() and nbad else 0.0
        rel = d[finite] / np.maximum(np.abs(exp[finite].astype(np.float64)), 1e-300)
        maxrel = float(rel.max()) if rel.size and nbad else 0.0
        scale = float(np.abs(exp[finite]).max()) if finite.any() else 0.0
        range_err = maxabs / max(scale, 1e-300) if nbad else 0.0
    zs = int(((out == 0) & (exp == 0) & (np.signbit(out) != np.signbit(exp))).sum())
    if nbad == 0 and nan_mis == 0:
        cls = "exact" if zs == 0 else "exact (sign of zero differs)"
    elif nan_mis == 0 and maxulp <= 1:
        cls = "within 1 ulp"
    elif nan_mis == 0 and range_err <= 2.0 ** -22:
        cls = "close (error <= 2^-22 of the largest value)"
    else:
        cls = "different"
    return dict(cls=cls, nbad=nbad, nan_mismatch=nan_mis, max_ulp=maxulp, max_abs=maxabs, max_rel=maxrel, err_vs_range=range_err, signed_zero_diff=zs, n_out=int(out.size), n_exp=int(exp.size))


# ------------------------------------------------------------------------------------------------ helpers
KEYS = ["id", "file", "sha256", "bytes", "hdu", "truth", "truth_src", "group", "tags", "expect", "note", "plane", "shape_xy", "bitpix", "bzero", "bscale", "blank", "compression"]


def manifest(w):
    out = []
    for c in json.load(open(os.path.join(w, "data", "manifest.json")))["cases"]:
        out.append({**{k: None for k in KEYS}, **c})
    return out


def write_csv(path, rows, fields=None):
    if not rows:
        return
    fields = fields or sorted({k for r in rows for k in r}, key=lambda k: list(rows[0]).index(k) if k in rows[0] else 99)
    with open(path, "w", newline="") as f:
        wr = csv.DictWriter(f, fieldnames=fields, extrasaction="ignore")
        wr.writeheader()
        wr.writerows(rows)


def pick(cases, groups=None, ids=None):
    return [c for c in cases if (not groups or c["group"] in groups) and (not ids or c["id"] in ids)]


def fpath(w, c):
    return os.path.join(w, "data", c["file"])


# ------------------------------------------------------------------------------------------------ verify
VERIFY_FIELDS = ["case", "group", "tags", "engine", "op", "dtype", "status", "cls", "nbad", "nan_mismatch", "max_ulp", "max_abs", "max_rel", "err_vs_range", "signed_zero_diff", "n_out", "n_exp", "expect", "bitpix", "compression", "msg"]


def cmd_verify(a):
    """Rows are written as they come (a crash loses nothing) and a repeated run continues where the file stops."""
    w = a.work
    E = engines(w)
    T = Truth(w)
    names = a.engines or list(E)
    cases = pick(manifest(w), a.groups, a.ids)
    path = os.path.join(w, "results", a.out)
    done = set()
    if os.path.exists(path) and a.resume:
        done = {(r["case"], r["engine"]) for r in csv.DictReader(open(path))}
    fh = open(path, "a" if done else "w", newline="")
    wr = csv.DictWriter(fh, fieldnames=VERIFY_FIELDS, extrasaction="ignore")
    if not done:
        wr.writeheader()
    dumpf = os.path.join(w, "out", "dump.bin")
    for c in cases:
        for n in names:
            if (c["id"], n) in done:
                continue
            for op, dt in (("full", "f32"), ("full", "f64"), ("center", "f32")):
                if op == "full" and dt == "f64" and c["bytes"] > 40e6:
                    continue  # the large files are checked in f32 and in the crop only (time)
                if c["expect"] in ("info",) and not (op == "full" and dt == "f32"):
                    continue
                if os.path.exists(dumpf):
                    os.remove(dumpf)
                r, wall = run_engine(E, n, fpath(w, c), c["hdu"], op, dt, 1, 0, c["plane"], dumpf)
                row = dict(case=c["id"], group=c["group"], tags=c["tags"], engine=n, op=op, dtype=dt, status=r.get("status"), msg=(r.get("msg") or "")[:200],
                           expect=c["expect"], bitpix=c["bitpix"], compression=c["compression"] or "")
                if r.get("status") == "ok" and c["expect"] == "ok" and os.path.exists(dumpf):
                    dtype = np.float32 if dt == "f32" else np.float64
                    out = np.fromfile(dumpf, dtype=dtype)
                    t = T.of(c)
                    exp = (crop_of(t) if op == "center" else t)
                    exp = F.to_f32(exp) if dt == "f32" else exp
                    row.update(compare(out, exp))
                elif r.get("status") == "ok" and c["expect"] in ("reject", "no_pixels"):
                    row["cls"] = "SILENT: read without error"
                    row["n_out"] = r.get("n")
                elif r.get("status") == "ok":
                    row["cls"] = "read (no truth)"
                    row["n_out"] = r.get("n")
                elif r.get("status") == "unsupported":
                    row["cls"] = "unsupported"
                else:
                    row["cls"] = "rejected" if c["expect"] in ("reject", "no_pixels") else "error"
                wr.writerow(row)
                fh.flush()
                print(c["id"], n, op, dt, row["cls"], file=sys.stderr, flush=True)
                if os.path.exists(dumpf):
                    os.remove(dumpf)
    fh.close()


# ------------------------------------------------------------------------------------------------ speed
def stats(ms):
    s = sorted(ms)
    n = len(s)
    p95 = s[min(n - 1, int(np.ceil(0.95 * n)) - 1)]
    return dict(n=n, median=statistics.median(s), mean=statistics.fmean(s), p95=p95, min=s[0], max=s[-1], stdev=(statistics.stdev(s) if n > 1 else 0.0),
                mad=statistics.median([abs(x - statistics.median(s)) for x in s]))


def cmd_speed(a):
    w = a.work
    E = engines(w)
    names = a.engines or list(E)
    cases = pick(manifest(w), a.groups, a.ids)
    ok = {}
    if a.verify_csv:  # skip pairs that never read the case in the verification
        for r in csv.DictReader(open(os.path.join(w, "results", a.verify_csv))):
            if r["op"] == "full" and r["dtype"] == "f32":
                ok[(r["case"], r["engine"])] = r["status"] == "ok"
    ops = a.ops
    samples, rows = [], []
    rng = random.Random(a.seed)
    plan = [(c, n, op) for c in cases for n in names for op in ops if ok.get((c["id"], n), True)]
    for rd in range(a.rounds):
        order = plan[:]
        rng.shuffle(order)  # every round has its own order: no engine is always first or always after a heavy one
        for c, n, op in order:
            load0 = os.getloadavg()[0]
            r, wall = run_engine(E, n, fpath(w, c), c["hdu"], op, "f32", a.reps, a.warmup, c["plane"])
            if r.get("status") != "ok":
                continue
            for i, t in enumerate(r["times_ns"]):
                samples.append(dict(case=c["id"], engine=n, op=op, round=rd, rep=i, ms=t / 1e6, load1=round(load0, 2), native_region=r.get("native_region")))
        print("round", rd + 1, "of", a.rounds, "done", time.strftime("%H:%M:%S"), "load", os.getloadavg(), file=sys.stderr, flush=True)
    write_csv(os.path.join(w, "results", a.out + "_samples.csv"), samples, ["case", "engine", "op", "round", "rep", "ms", "load1", "native_region"])
    key = {}
    for s in samples:
        key.setdefault((s["case"], s["engine"], s["op"]), []).append(s["ms"])
    for (c, n, op), v in sorted(key.items()):
        d = dict(case=c, engine=n, op=op)
        d.update({k: round(x, 4) if isinstance(x, float) else x for k, x in stats(v).items()})
        rows.append(d)
    write_csv(os.path.join(w, "results", a.out + ".csv"), rows, ["case", "engine", "op", "n", "median", "p95", "min", "max", "mean", "stdev", "mad"])


# ------------------------------------------------------------------------------------------------ memory, process
def run_wait4(cmd, env, tmp):
    """Runs one process and returns (wall seconds, peak resident KB, CPU seconds, stdout). The peak is the one of THIS process:
    `rsswrap` (a 1 MB program) forks it, so no RSS of this big Python driver is inherited."""
    import tempfile
    wrap = os.path.join(os.path.dirname(os.path.abspath(tmp)), "bin", "rsswrap")
    with tempfile.TemporaryFile(dir=tmp) as so, tempfile.TemporaryFile(dir=tmp) as se:
        t = time.perf_counter()
        p = subprocess.run([wrap] + cmd, stdout=so, stderr=se, env=env)
        wall = time.perf_counter() - t
        so.seek(0)
        se.seek(0)
        txt = so.read().decode("utf8", "replace")
        err = se.read().decode("utf8", "replace")
    rss, cpu = 0, 0.0
    for line in err.splitlines():
        if line.startswith("@@RSS"):
            _, r, u, s_ = line.split()
            rss, cpu = int(r), float(u) + float(s_)
    return wall, rss, cpu, txt


def build_cmd(E, n, file, hdu, op, dt, reps, warm, plane):
    e = E[n]
    cmd = list(e["cmd"])
    if cmd[0].endswith("readers-harness"):
        args = [file, str(hdu), op, dt, str(reps), str(warm), str(e["arg_threads"]), "-" if plane is None else str(plane)]
    elif "py_runner.py" in " ".join(cmd):
        args = [file, str(hdu), op, dt, str(reps), str(warm), str(e["arg_threads"]), "-" if plane is None else str(plane)]
    elif e["arg_threads"] is None:
        args = [file, str(hdu), op, dt, str(reps), str(warm), "-" if plane is None else str(plane)]
    else:
        args = [file, str(hdu), op, dt, str(reps), str(warm), str(e["arg_threads"]), "-" if plane is None else str(plane)]
    env = dict(os.environ)
    env.update(e["env"])
    return cmd + args, env


def cmd_memory(a):
    w = a.work
    E = engines(w)
    names = a.engines or list(E)
    cases = pick(manifest(w), a.groups, a.ids)
    rows = []
    tmp = os.path.join(w, "out")
    for c in cases:
        for n in names:
            vals = {}
            for op in ("header", "full"):
                best = []
                for _ in range(a.repeat):
                    cmd, env = build_cmd(E, n, fpath(w, c), c["hdu"], op, "f32", 1, 0, c["plane"])
                    wall, rss, cpu, txt = run_wait4(cmd, env, tmp)
                    ok = '"status":"ok"' in txt.replace(" ", "")
                    if ok:
                        best.append((rss, cpu, wall))
                vals[op] = (statistics.median([b[0] for b in best]) if best else None, statistics.median([b[1] for b in best]) if best else None)
            row = dict(case=c["id"], engine=n, rss_header_mb=None, rss_full_mb=None, rss_delta_mb=None, cpu_full_s=None)
            if vals["header"][0] is not None:
                row["rss_header_mb"] = round(vals["header"][0] / 1024, 1)
            if vals["full"][0] is not None:
                row["rss_full_mb"] = round(vals["full"][0] / 1024, 1)
                row["cpu_full_s"] = round(vals["full"][1], 3)
                if vals["header"][0] is not None:
                    row["rss_delta_mb"] = round((vals["full"][0] - vals["header"][0]) / 1024, 1)
            rows.append(row)
            print(row, file=sys.stderr, flush=True)
    write_csv(os.path.join(w, "results", a.out), rows)


def cmd_process(a):
    w = a.work
    E = engines(w)
    names = a.engines or list(E)
    cases = pick(manifest(w), a.groups, a.ids)
    rng = random.Random(a.seed)
    samples = []
    plan = [(c, n, op) for c in cases for n in names for op in a.ops]
    tmp = os.path.join(w, "out")
    for rd in range(a.rounds):
        order = plan[:]
        rng.shuffle(order)
        for c, n, op in order:
            cmd, env = build_cmd(E, n, fpath(w, c), c["hdu"], op, "f32", 1, 0, c["plane"])
            wall, rss, cpu, txt = run_wait4(cmd, env, tmp)
            if '"status":"ok"' in txt.replace(" ", ""):
                samples.append(dict(case=c["id"], engine=n, op=op, round=rd, wall_ms=wall * 1e3, cpu_ms=cpu * 1e3, rss_mb=rss / 1024))
    rows = []
    key = {}
    for s in samples:
        key.setdefault((s["case"], s["engine"], s["op"]), []).append(s)
    for (c, n, op), v in sorted(key.items()):
        st = stats([x["wall_ms"] for x in v])
        rows.append(dict(case=c, engine=n, op=op, n=st["n"], wall_median_ms=round(st["median"], 2), wall_p95_ms=round(st["p95"], 2), wall_min_ms=round(st["min"], 2),
                         cpu_median_ms=round(statistics.median([x["cpu_ms"] for x in v]), 2), rss_median_mb=round(statistics.median([x["rss_mb"] for x in v]), 1)))
    write_csv(os.path.join(w, "results", a.out + "_samples.csv"), samples, ["case", "engine", "op", "round", "wall_ms", "cpu_ms", "rss_mb"])
    write_csv(os.path.join(w, "results", a.out), rows)


# ------------------------------------------------------------------------------------------------ the CLI
def cmd_cli(a):
    """`astrocrab -v detect FILE --threads T` prints 'reading N ms' (the step that is the reader, as `detect` uses it).
    The whole process also finds stars, so its total is NOT a reader time: it is reported only to show the share."""
    import re
    w = a.work
    cases = pick(manifest(w), a.groups, a.ids)
    exe = os.path.join(w, "target", "release", "astrocrab")
    rows = []
    for c in cases:
        for threads in a.threads:
            reads, walls = [], []
            for i in range(a.warmup + a.reps):
                cmd = [exe, "-v", "detect", fpath(w, c), "--threads", str(threads), "--part", str(c["hdu"])]
                t = time.perf_counter()
                p = subprocess.run(cmd, capture_output=True, text=True, cwd=os.path.join(w, "out", "cli"))
                wall = time.perf_counter() - t
                m = re.search(r"^reading\s+([0-9.]+) ms", p.stderr, re.M)
                if not m:
                    reads = None
                    msg = (p.stderr.strip().splitlines() or ["?"])[-1][:200]
                    break
                if i >= a.warmup:
                    reads.append(float(m.group(1)))
                    walls.append(wall * 1e3)
            if reads:
                s1, s2 = stats(reads), stats(walls)
                rows.append(dict(case=c["id"], threads=threads, status="ok", reading_median_ms=round(s1["median"], 2), reading_p95_ms=round(s1["p95"], 2), reading_min_ms=round(s1["min"], 2),
                                 process_median_ms=round(s2["median"], 1), process_p95_ms=round(s2["p95"], 1), n=s1["n"]))
            else:
                rows.append(dict(case=c["id"], threads=threads, status="error", msg=msg))
            print(rows[-1], file=sys.stderr, flush=True)
    write_csv(os.path.join(w, "results", a.out), rows)


# ------------------------------------------------------------------------------------------------ environment
def sh(cmd):
    try:
        return subprocess.run(cmd, shell=True, capture_output=True, text=True, timeout=20).stdout.strip()
    except Exception as e:  # noqa
        return "?" + str(e)


def cmd_env(a):
    w = a.work
    env = dict(
        date=time.strftime("%Y-%m-%d %H:%M:%S %z"), kernel=platform.platform(), cpu=sh("lscpu | grep 'Model name' | sed 's/.*: *//'"),
        logical_cpus=os.cpu_count(), ram=sh("free -m | awk '/Mem:/ {print $2\" MB total, \"$7\" MB available\"}'"), governor=sh("cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor"),
        loadavg_start=os.getloadavg(), gcc=sh("gcc --version | head -1"), rustc=sh("rustc --version"), cargo=sh("cargo --version"),
        java=sh(os.path.join(w, "jdk/bin/java") + " -version 2>&1 | head -1"), go=sh(os.path.join(w, "go/bin/go") + " version"),
        python=sh(os.path.join(w, "venv/bin/python") + " --version"), pip=sh(os.path.join(w, "venv/bin/python") + " -m pip list 2>/dev/null | grep -iE 'numpy|astropy|fitsio|pyerfa' || uv pip list --python " + os.path.join(w, "venv/bin/python") + " 2>/dev/null | grep -iE 'numpy|astropy|fitsio'"),
        cfitsio="CFITSIO 4.6.2 (HEASARC tarball, ./configure CFLAGS=-O3, static libcfitsio.a, no curl)", gnuastro=sh("LD_LIBRARY_PATH=" + os.path.join(w, "gnuastro-root/usr/lib/x86_64-linux-gnu") + " " + os.path.join(w, "gnuastro-root/usr/bin/astfits") + " --version | head -1"),
        crabfits_commit=sh("git -C %s rev-parse --short HEAD" % os.path.join(HERE, "..", "..")), rust_profile="release: opt-level 3, lto thin, codegen-units 1, no target-cpu=native",
        c_flags="-O3 -DNDEBUG, no -march=native", page_cache="warm: files are read before timing; the system cache is never dropped",
    )
    os.makedirs(os.path.join(w, "results"), exist_ok=True)
    F.dump_json(os.path.join(w, "results", "environment.json"), env)
    print(json.dumps(env, indent=1))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", required=True, help="working folder (data/, bin/, results/ ...)")
    sub = ap.add_subparsers(dest="cmd", required=True)

    def common(p):
        p.add_argument("--engines", nargs="*")
        p.add_argument("--groups", nargs="*")
        p.add_argument("--ids", nargs="*")
        return p
    p = common(sub.add_parser("verify")); p.add_argument("--out", default="verify.csv"); p.add_argument("--resume", action="store_true"); p.set_defaults(f=cmd_verify)
    p = common(sub.add_parser("speed")); p.add_argument("--out", default="speed"); p.add_argument("--rounds", type=int, default=4); p.add_argument("--reps", type=int, default=8)
    p.add_argument("--warmup", type=int, default=2); p.add_argument("--ops", nargs="*", default=["header", "full", "center"]); p.add_argument("--seed", type=int, default=1); p.add_argument("--verify-csv"); p.set_defaults(f=cmd_speed)
    p = common(sub.add_parser("memory")); p.add_argument("--out", default="memory.csv"); p.add_argument("--repeat", type=int, default=3); p.set_defaults(f=cmd_memory)
    p = common(sub.add_parser("process")); p.add_argument("--out", default="process.csv"); p.add_argument("--rounds", type=int, default=15); p.add_argument("--ops", nargs="*", default=["full"]); p.add_argument("--seed", type=int, default=2); p.set_defaults(f=cmd_process)
    p = common(sub.add_parser("cli")); p.add_argument("--out", default="cli.csv"); p.add_argument("--reps", type=int, default=20); p.add_argument("--warmup", type=int, default=3); p.add_argument("--threads", type=int, nargs="*", default=[1]); p.set_defaults(f=cmd_cli)
    p = sub.add_parser("env"); p.set_defaults(f=cmd_env)
    a = ap.parse_args()
    a.work = os.path.abspath(a.work)
    os.makedirs(os.path.join(a.work, "results"), exist_ok=True)
    a.f(a)


if __name__ == "__main__":
    main()
