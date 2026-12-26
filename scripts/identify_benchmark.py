#!/usr/bin/env python3
"""Times `astrocrab identify --offline` on images of different sizes and reports the peak memory.

  identify_benchmark.py BINARY [RUNS]

Offline means that only the work on the image is measured: no service is asked. Each case is run RUNS times (default 7)
after one warm-up, and the median and the range are printed as JSON. Nothing is written but the reports in a folder of
~/.cache/astrocrab-work. There is no comparison with Gnuastro: `identify` replicates no Gnuastro program (its
detection is `astrocrab detect`, compared with Gnuastro in docs/detect.md)."""
import json, os, shutil, statistics, subprocess, sys, time
from pathlib import Path
WORKBASE = Path(os.environ.get("ASTROCRAB_WORK", Path.home() / ".cache/astrocrab-work"))

HERE = Path(__file__).resolve().parent.parent
BINARY = sys.argv[1]
RUNS = int(sys.argv[2]) if len(sys.argv) > 2 else 7
WORK = WORKBASE / "bench"


def synthetic(path, width, height, seed=1):
    """Noise around 100 with 1 sigma, a TAN WCS and a star every 97 x 89 pixels with a known place. No date."""
    import array, random
    rng = random.Random(seed)
    pixels = array.array("f", (100.0 + rng.gauss(0.0, 1.0) for _ in range(width * height)))
    sigma = 1.8
    for cy in range(45, height - 20, 89):
        for cx in range(50, width - 20, 97):
            amp = 150.0 + 100.0 * rng.random()
            for y in range(cy - 9, cy + 10):
                for x in range(cx - 9, cx + 10):
                    pixels[y * width + x] += amp * 2.718281828 ** (-((x + 1 - cx - 0.3) ** 2 + (y + 1 - cy - 0.6) ** 2) / (2 * sigma**2))
    pixels.byteswap() if sys.byteorder == "little" else None
    cards = ["SIMPLE  =                    T", "BITPIX  =                  -32", "NAXIS   =                    2",
             f"NAXIS1  = {width:>20}", f"NAXIS2  = {height:>20}", "CTYPE1  =           'RA---TAN'",
             "CTYPE2  =           'DEC--TAN'", "CRVAL1  =                150.0", "CRVAL2  =                  2.0",
             f"CRPIX1  = {width / 2 + 0.5:>20}", f"CRPIX2  = {height / 2 + 0.5:>20}", "CD1_1   =              -0.0001",
             "CD1_2   =                  0.0", "CD2_1   =                  0.0", "CD2_2   =               0.0001", "END"]
    head = "".join(f"{c:<80}" for c in cards).encode()
    head += b" " * (-len(head) % 2880)
    data = pixels.tobytes()
    path.write_bytes(head + data + b"\0" * (-len(data) % 2880))


CASES = [
    ("site/sky.fits", "256 x 256", ["--pixel", "50", "35"]),
    ("synthetic-1024.fits", "1024 x 1024", ["--pixel", "50", "45"]),
    ("synthetic-3072.fits", "3072 x 3080", ["--pixel", "1505", "1380"]),
]


def once(image, extra, report):
    args = [BINARY, "identify", str(HERE / image), *extra, "--offline", "--json", "--report", str(report)]
    start = time.perf_counter()
    out = subprocess.run(args, capture_output=True, text=True, cwd=HERE)
    seconds = time.perf_counter() - start
    if out.returncode:
        raise SystemExit(out.stderr)
    return seconds, json.loads(out.stdout)


WORK.mkdir(parents=True, exist_ok=True)
synthetic(WORK / "synthetic-1024.fits", 1024, 1024)
synthetic(WORK / "synthetic-3072.fits", 3072, 3080)
results = []
for image, size, extra in CASES:
    image = str(WORK / image) if image.startswith("synthetic") else image
    report = WORK / "r.json"
    once(image, extra, report)
    times = [once(image, extra, report)[0] for _ in range(RUNS)]
    # The peak of one run, apart from the others
    # Memory is read by a small program of its own: a child inherits the peak of the process that starts it
    probe = subprocess.run(
        [sys.executable, "-I", "-c",
         "import os,subprocess,sys;c=subprocess.Popen(sys.argv[1:],stdout=subprocess.PIPE,stderr=subprocess.DEVNULL);"
         "b=c.stdout.read();_,_,u=os.wait4(c.pid,0);sys.stderr.write(str(u.ru_maxrss));sys.stdout.buffer.write(b)",
         BINARY, "identify", str(HERE / image), *extra, "--offline", "--json"],
        capture_output=True, cwd=HERE)
    kb = int(probe.stderr)
    body = probe.stdout
    status = json.loads(body)["measurement"]["status"]
    results.append({"image": image, "size": size, "runs": RUNS, "median_s": round(statistics.median(times), 3),
                    "min_s": round(min(times), 3), "max_s": round(max(times), 3), "peak_mb": round(kb / 1024, 1),
                    "measurement": status})
shutil.rmtree(WORK, ignore_errors=True)
print(json.dumps({"binary": BINARY, "cpus": os.cpu_count(), "results": results}, indent=1))
