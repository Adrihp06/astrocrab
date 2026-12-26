#!/usr/bin/env python3
"""Time and memory of `astrocrab compare` on simulated pairs of growing size, repeated, reproducible from a seed.

  compare_benchmark.py WORKDIR [--sizes 512,1024,2048] [--repeats 5] [--threads N] [--binary PATH]

WORKDIR must be outside the repository, /tmp and /dev/shm (the images are written there and can be removed afterwards).
Pure Python 3 generator (noise plus Gaussian stars, a different seeing, sky and flux scale in the science image, one
pointing shift). Reports, per size, the median and range of the wall time over the repeats, the steps that take longest from
the program's own timings, and the peak memory of the process (ru_maxrss of the child)."""
import array, json, math, os, random, resource, statistics as st, subprocess, sys, time

args = sys.argv[1:]
if not args:
    sys.exit(__doc__)
work = os.path.abspath(args[0])
opt = lambda k, d: args[args.index(k) + 1] if k in args else d
sizes = [int(x) for x in opt("--sizes", "512,1024,2048").split(",")]
repeats = int(opt("--repeats", "5"))
threads = opt("--threads", None)
binary = opt("--binary", os.environ.get("ASTROCRAB", "astrocrab"))
if work.startswith("/tmp") or work.startswith("/dev/shm") or work.startswith(os.getcwd() + os.sep):
    sys.exit("use a work directory outside the repository, /tmp and /dev/shm")
os.makedirs(work, exist_ok=True)


def card(k, v):
    return ("%-8s= %20s" % (k, v)).ljust(80)


def write(path, n, px, shift, filt):
    c = n / 2 + 0.5
    cards = [card("SIMPLE", "T"), card("BITPIX", "-32"), card("NAXIS", "2"), card("NAXIS1", n), card("NAXIS2", n),
             card("CTYPE1", "'RA---TAN'"), card("CTYPE2", "'DEC--TAN'"), card("CRVAL1", "150.0"), card("CRVAL2", "2.2"),
             card("CRPIX1", "%.3f" % (c + shift[0])), card("CRPIX2", "%.3f" % (c + shift[1])),
             card("CD1_1", "-1.3888889E-04"), card("CD1_2", "0.0"), card("CD2_1", "0.0"), card("CD2_2", "1.3888889E-04"),
             card("FILTER", "'%-8s'" % filt), card("DATE-OBS", "'2026-03-01T03:00:00'"), card("EXPTIME", "60.0"), "END".ljust(80)]
    head = "".join(cards)
    head = head.ljust(-(-len(head) // 2880) * 2880).encode()
    a = array.array("f", px)
    a.byteswap()
    body = a.tobytes()
    body += b"\0" * ((-len(body)) % 2880)
    open(path, "wb").write(head + body)


def make(n, seed):
    r = random.Random(seed)
    stars = [(r.uniform(12, n - 12), r.uniform(12, n - 12), 10 ** r.uniform(3.0, 4.6)) for _ in range(max(40, n * n // 1500))]
    out = []
    for fwhm, sky, noise, scale, shift in ((2.6, 80.0, 2.5, 1.0, (0.0, 0.0)), (3.4, 300.0, 4.0, 2.2, (0.7, -0.4))):
        s = fwhm / 2.3548
        px = [sky + noise * r.gauss(0, 1) for _ in range(n * n)]
        for x, y, f in stars:
            x, y = x + shift[0], y + shift[1]
            for j in range(int(y) - 8, int(y) + 9):
                for i in range(int(x) - 8, int(x) + 9):
                    if 0 <= i < n and 0 <= j < n:
                        px[j * n + i] += scale * f / (2 * math.pi * s * s) * math.exp(-((i + 1 - x) ** 2 + (j + 1 - y) ** 2) / (2 * s * s))
        out.append((px, shift))
    return out


result = []
for n in sizes:
    sci = os.path.join(work, f"science_{n}.fits")
    ref = os.path.join(work, f"reference_{n}.fits")
    if not (os.path.exists(sci) and os.path.exists(ref)):
        (rp, rs), (sp, ss) = make(n, 5 + n)
        write(ref, n, rp, rs, "r")
        write(sci, n, sp, ss, "r")
    walls, last = [], None
    peak = 0
    for _ in range(repeats):
        before = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
        t = time.perf_counter()
        cmd = [binary, "compare", sci, ref, "--json"] + (["--threads", threads] if threads else [])
        p = subprocess.run(cmd, capture_output=True, text=True)
        walls.append(time.perf_counter() - t)
        peak = max(peak, resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)
        last = json.loads(p.stdout) if p.stdout.startswith("{") else {"status": "no result", "exit": p.returncode}
    steps = sorted(last.get("timings_ms", []), key=lambda s: -s["ms"])[:4]
    result.append({"size": f"{n}x{n}", "megapixels": n * n / 1e6, "repeats": repeats, "wall_seconds_median": st.median(walls),
                   "wall_seconds_min": min(walls), "wall_seconds_max": max(walls), "peak_memory_mb": peak / 1024,
                   "status": last.get("status"), "slowest_steps_ms": steps})
print(json.dumps({"binary": binary, "threads": threads or "all", "cpus": os.cpu_count(), "runs": result}, indent=2))
open(os.path.join(work, "benchmark.json"), "w").write(json.dumps({"threads": threads or "all", "cpus": os.cpu_count(), "runs": result}, indent=2))
