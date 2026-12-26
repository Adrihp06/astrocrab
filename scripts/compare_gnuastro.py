#!/usr/bin/env python3
"""Compare the Gaussian blur used by `astrocrab compare` with Gnuastro's astconvolve on the same image and the same kernel.

Pure Python 3 (no numpy). The image is noise plus Gaussian stars, written once as raw float32 and as FITS; the kernel is the
separable Gaussian that astrocrab uses (3.5 sigma radius), written as a 2-D FITS kernel so both programs do the same maths.
Only the interior is compared (Gnuastro corrects the edges, astrocrab leaves them without data).

  scripts/compare_gnuastro.py WORKDIR [--size 1024] [--sigma 2.0] [--threads 4]

WORKDIR must be outside the repository (use ~/.cache/astrocrab-work/stage-5/gnuastro). Needs the Gnuastro root of
~/.cache/astrocrab-work/stage-2/gnuastro/root and a cargo environment (CARGO_TARGET_DIR is respected).
"""
import array, math, os, random, re, struct, subprocess, sys, time, json
from pathlib import Path
WORKBASE = Path(os.environ.get("ASTROCRAB_WORK", Path.home() / ".cache/astrocrab-work"))

ROOT = str(WORKBASE / "stage-2/gnuastro/root/usr")


def fits_write(path, w, h, px):
    cards = ["SIMPLE  =                    T", "BITPIX  =                  -32", "NAXIS   =                    2",
             f"NAXIS1  = {w:20d}", f"NAXIS2  = {h:20d}", "END"]
    head = "".join(c.ljust(80) for c in cards)
    head = head.ljust(((len(head) + 2879) // 2880) * 2880).encode()
    a = array.array("f", px)
    a.byteswap()
    data = a.tobytes()
    data += b"\0" * ((-len(data)) % 2880)
    open(path, "wb").write(head + data)


def fits_read(path):
    """First HDU with a 2-D image (Gnuastro writes an empty primary and the image in the next one)."""
    d = open(path, "rb").read()
    i = 0
    while i < len(d):
        cards = {}
        while True:
            blk = d[i:i + 2880]
            i += 2880
            end = False
            for k in range(0, 2880, 80):
                c = blk[k:k + 80].decode("latin1")
                if c[:3] == "END":
                    end = True
                    break
                if c[8:10] == "= ":
                    cards[c[:8].strip()] = c[10:].split("/")[0].strip()
            if end:
                break
        bp = abs(int(cards["BITPIX"])) // 8
        n = int(cards.get("NAXIS", "0"))
        if n < 2:
            continue
        w, h = int(cards["NAXIS1"]), int(cards["NAXIS2"])
        if int(cards["BITPIX"]) != -32:
            sys.exit("expected float32 data from Gnuastro")
        a = array.array("f")
        a.frombytes(d[i:i + bp * w * h])
        if sys.byteorder == "little":
            a.byteswap()
        return w, h, a
    sys.exit("no image in " + path)


def main():
    args = sys.argv[1:]
    if not args:
        sys.exit(__doc__)
    work = os.path.abspath(args[0])
    opt = lambda k, d: type(d)(args[args.index(k) + 1]) if k in args else d
    size, sigma, threads = opt("--size", 1024), opt("--sigma", 2.0), opt("--threads", 4)
    if work.startswith("/tmp") or work.startswith("/dev/shm") or work.startswith(os.getcwd() + os.sep):
        sys.exit("use a work directory outside the repository, /tmp and /dev/shm")
    os.makedirs(work, exist_ok=True)
    rng = random.Random(7)
    px = [rng.gauss(100.0, 5.0) for _ in range(size * size)]
    for _ in range(size // 3):
        cx, cy, f = rng.uniform(10, size - 10), rng.uniform(10, size - 10), rng.uniform(500, 50000)
        for y in range(int(cy) - 8, int(cy) + 9):
            for x in range(int(cx) - 8, int(cx) + 9):
                px[y * size + x] += f / (2 * math.pi * 1.7 ** 2) * math.exp(-((x - cx) ** 2 + (y - cy) ** 2) / (2 * 1.7 ** 2))
    raw = os.path.join(work, "image.f32")
    open(raw, "wb").write(array.array("f", px).tobytes())
    fits_write(os.path.join(work, "image.fits"), size, size, px)
    r = int(math.ceil(3.5 * sigma))
    t = [math.exp(-0.5 * (i / sigma) ** 2) for i in range(-r, r + 1)]
    s = sum(t)
    t = [v / s for v in t]
    side = 2 * r + 1
    fits_write(os.path.join(work, "kernel.fits"), side, side, [t[j] * t[i] for j in range(side) for i in range(side)])

    env = dict(os.environ, LD_LIBRARY_PATH=ROOT + "/lib/x86_64-linux-gnu")
    result = {"size": size, "sigma": sigma, "threads": threads, "kernel_side": side}
    for domain in ("spatial", "frequency"):
        out = os.path.join(work, f"gnuastro_{domain}.fits")
        if os.path.exists(out):
            os.remove(out)
        best = 1e9
        for _ in range(3):
            if os.path.exists(out):
                os.remove(out)
            t0 = time.perf_counter()
            subprocess.run([ROOT + "/bin/astconvolve", os.path.join(work, "image.fits"), "--kernel", os.path.join(work, "kernel.fits"),
                            "--domain", domain, "--numthreads", str(threads), "--output", out, "--quiet",
                            "--minmapsize=1000000000", "--type=float32", "--hdu=0", "--khdu=0", "--numchannels=1,1", f"--tilesize={size},{size}"], env=env, check=True,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            best = min(best, time.perf_counter() - t0)
        result[f"gnuastro_{domain}_seconds_wall_with_io"] = round(best, 4)

    # What Gnuastro costs without the image: the same call on a tiny one (start-up, reading the kernel, writing).
    fits_write(os.path.join(work, "tiny.fits"), 32, 32, [0.0] * 1024)
    tiny = os.path.join(work, "tiny_out.fits")
    best = 1e9
    for _ in range(3):
        if os.path.exists(tiny):
            os.remove(tiny)
        t0 = time.perf_counter()
        subprocess.run([ROOT + "/bin/astconvolve", os.path.join(work, "tiny.fits"), "--kernel", os.path.join(work, "kernel.fits"),
                        "--domain", "frequency", "--numthreads", str(threads), "--output", tiny, "--quiet", "--minmapsize=1000000000",
                        "--type=float32", "--hdu=0", "--khdu=0", "--numchannels=1,1", "--tilesize=32,32"], env=env, check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        best = min(best, time.perf_counter() - t0)
    result["gnuastro_fixed_cost_seconds_tiny_image"] = round(best, 4)
    outraw = os.path.join(work, "astrocrab.f32")
    e = dict(os.environ, ASTROCRAB_BENCH_IN=raw, ASTROCRAB_BENCH_W=str(size), ASTROCRAB_BENCH_H=str(size),
             ASTROCRAB_BENCH_SIGMA=str(sigma), ASTROCRAB_BENCH_THREADS=str(threads), ASTROCRAB_BENCH_OUT=outraw)
    p = subprocess.run(["cargo", "test", "--release", "--lib", "blur_a_raw_image", "--", "--nocapture"], env=e, capture_output=True, text=True)
    m = re.search(r"BENCH_SECONDS ([0-9.]+)", p.stdout)
    if not m:
        sys.exit(p.stdout + p.stderr)
    result["astrocrab_seconds_compute_only_best_of_5"] = float(m.group(1))
    mine = array.array("f")
    mine.frombytes(open(outraw, "rb").read())
    for domain in ("spatial", "frequency"):
        _, _, g = fits_read(os.path.join(work, f"gnuastro_{domain}.fits"))
        worst = ref = 0.0
        n = 0
        for y in range(r + 2, size - r - 2, 3):
            for x in range(r + 2, size - r - 2, 3):
                a, b = mine[y * size + x], g[y * size + x]
                worst = max(worst, abs(a - b))
                ref = max(ref, abs(b))
                n += 1
        result[f"max_abs_difference_vs_{domain}"] = worst
        result[f"max_abs_difference_vs_{domain}_relative_to_max_pixel"] = worst / ref
        result["pixels_compared"] = n
    print(json.dumps(result, indent=2))
    open(os.path.join(work, "result.json"), "w").write(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
