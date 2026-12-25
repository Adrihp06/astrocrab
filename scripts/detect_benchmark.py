#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy", "scipy", "astropy"]
# ///
"""Compares `astrocrab detect` with Gnuastro and SExtractor. The results are in docs/detect.md.

  detect_benchmark.py quality IMAGE.fits...     sources put into real images, and the negative of each image
  detect_benchmark.py made                      the same in made-up images: noise, slopes, galaxies, few counts
  detect_benchmark.py outside IMAGE.fits MINUTES MAGNITUDE    against Pan-STARRS, asking VizieR once
  detect_benchmark.py speed FEW.fits MANY.fits  whole programs, one after another. Nothing else should be running

The other programs are only run, never read. Where they are is told by the environment:
  ASTROCRAB    the binary (target/x86_64-unknown-linux-musl/release/astrocrab)
  GNUASTRO     folders with its programs, separated by colons; the first one is used for quality. FOLDER=CONF gives the
               folder with its .conf files too, for a package that is not installed in its place
  SEXTRACTOR   the program
  WORK         folder for temporary files (~/.cache/astrocrab-detect)
Images have to be plain: one float image in the first part, in linear units."""
import csv, io, os, shutil, statistics, subprocess, sys, tempfile, time, warnings
from pathlib import Path

import numpy as np
from astropy.io import fits
from astropy.wcs import WCS
from scipy.ndimage import gaussian_filter
from scipy.optimize import least_squares
from scipy.spatial import cKDTree

warnings.simplefilter("ignore")
HERE = Path(__file__).resolve().parent.parent
OURS = os.environ.get("ASTROCRAB", str(HERE / "target/x86_64-unknown-linux-musl/release/astrocrab"))
CONF = dict((f + "=").split("=")[:2] for f in os.environ.get("GNUASTRO", "/usr/bin").split(":"))
GNUASTRO = list(CONF)
SEXTRACTOR = os.environ.get("SEXTRACTOR", "source-extractor")
WORK = Path(os.environ.get("WORK", Path.home() / ".cache/astrocrab-detect"))
WORK.mkdir(parents=True, exist_ok=True)
FWHM = 2.3548


# --- The programs -----------------------------------------------------------------------------------------------------
def run(cmd, cwd=None, notes=False):
    r = subprocess.run([str(c) for c in cmd], cwd=cwd, capture_output=True, text=True)
    if r.returncode:
        raise RuntimeError(f"{Path(cmd[0]).name}: {(r.stderr or r.stdout).strip()[:400]}")
    return (r.stdout, r.stderr) if notes else r.stdout


def desk(where=None):
    d = tempfile.mkdtemp(dir=WORK)
    if CONF.get(where):
        shutil.copytree(CONF[where], d + "/.gnuastro")
    Path(d, "c.conv").write_text("CONV NORM\n1 2 1\n2 4 2\n1 2 1\n")
    Path(d, "empty.sex").write_text("")
    return d


def ours(image, threshold):
    command = [OURS, "detect", image, "--threshold", threshold, "--threads", 4]
    if str(image).endswith(".negative.fits"):
        # The negative has no stars: they are as wide as in the image itself.
        notes = run([OURS, "detect", str(image).replace(".negative.", ".with.")], notes=True)[1]
        if "stars are " in notes:
            command += ["--fwhm", notes.split("stars are ")[1].split()[0]]
    rows = list(csv.DictReader(io.StringIO(run(command))))
    get = lambda k: np.array([float(r[k] or "nan") for r in rows])
    return {"x": get("x"), "y": get("y"), "flux": get("flux"), "error": get("flux_error"), "place": get("error_pixels"),
            "marked": np.array([bool({"edge", "bad_pixels", "cosmic_ray", "trail"} & set(r["flags"].split())) for r in rows], bool)}


SEX_COLUMNS = ["XWIN_IMAGE", "YWIN_IMAGE", "FLUX_AUTO", "FLUXERR_AUTO", "ERRX2WIN_IMAGE", "ERRY2WIN_IMAGE", "FLAGS",
               "FWHM_IMAGE", "ELLIPTICITY", "THETA_IMAGE", "ALPHA_J2000", "DELTA_J2000"]


def sextractor_command(image, d, threshold, area=5, gain=0):
    Path(d, "columns").write_text("\n".join(SEX_COLUMNS))
    return [SEXTRACTOR, image, "-c", "empty.sex", "-CATALOG_NAME", "s.cat", "-CATALOG_TYPE", "ASCII", "-PARAMETERS_NAME",
            "columns", "-FILTER_NAME", "c.conv", "-DETECT_THRESH", threshold, "-ANALYSIS_THRESH", threshold,
            "-DETECT_MINAREA", area, "-GAIN_KEY", "NONE_", "-GAIN", gain, "-SATUR_KEY", "NONE_", "-SATUR_LEVEL", "1e9",
            "-MEMORY_PIXSTACK", "3000000", "-MEMORY_OBJSTACK", "20000", "-VERBOSE_TYPE", "QUIET"]


def sextractor(image, threshold, area=5, gain=0):
    d = desk()
    try:
        run(sextractor_command(image, d, threshold, area, gain), d)
        a = np.loadtxt(d + "/s.cat", ndmin=2).reshape(-1, len(SEX_COLUMNS))
        place = np.sqrt((a[:, 4] + a[:, 5]) / 2)
        return {"x": a[:, 0], "y": a[:, 1], "flux": a[:, 2], "error": a[:, 3], "place": place, "flags": a[:, 6], "fwhm": a[:, 7]}
    finally:
        shutil.rmtree(d)


def gnuastro_commands(image, where, threads, compact=None, extra=(), segment=()):
    """NoiseChisel, Segment and MakeCatalog. `compact` is the width of the stars, to look for them and not for faint light."""
    n, noise, clumps = f"--numthreads={threads}", list(extra), list(segment)
    first = []
    if compact:
        first = [[f"{where}/astmkprof", f"--kernel=gaussian,{compact},3", "--oversample=1", "-ok.fits", "-q"]]
        noise += ["--kernel=k.fits", "--khdu=1", "--snminarea=5", "--detgrowquant=0.95", "--erode=1", "--erodengb=4"]
        clumps = ["--kernel=k.fits", "--khdu=1", "--snminarea=5"]
    columns = "--ids --x --y --sum --sum-error --sn --num-clumps".split()
    if not compact:
        columns += "--semi-major --axis-ratio --position-angle".split() + ["--ra", "--dec"] * ("CTYPE1" in fits.getheader(image))
    return first + [[f"{where}/astnoisechisel", image, "-h0", "-odet.fits", n, "-q", *noise],
                    [f"{where}/astsegment", "det.fits", "-oseg.fits", n, "-q", *clumps],
                    [f"{where}/astmkcatalog", "seg.fits", "--clumpscat", "-ocat.fits", n, "-q", *columns]]


def quick_commands(image, where, threads, extra=()):
    """The shortest way to a catalogue with Gnuastro: sky, filter, connected pixels. It does not separate sources."""
    n = f"--numthreads={threads}"
    columns = "--ids --x --y --ra --dec --sum --sn --semi-major --axis-ratio --position-angle".split()
    return [[f"{where}/astmkprof", "--kernel=gaussian,2,3", "--oversample=1", "-ok.fits", "-q"],
            [f"{where}/aststatistics", image, "-h0", "--sky", "-osky.fits", n, "-q", *extra],
            [f"{where}/astconvolve", image, "-h0", "--kernel=k.fits", "--domain=spatial", "-oc.fits", n, "-q"],
            [f"{where}/astarithmetic", "c.fits", "-h1", "sky_sky.fits", "-hSKY", "-", "sky_sky.fits", "-hSKY_STD", "/", "1",
             "gt", "2", "connected-components", "-g1", "-olab.fits", n, "-q"],
            [f"{where}/astmkcatalog", "lab.fits", "-h1", f"--valuesfile={image}", "--valueshdu=0", "--insky=sky_sky.fits",
             "--skyhdu=SKY", "--instd=sky_sky.fits", "--stdhdu=SKY_STD", "-ocat.fits", n, "-q", *columns]]


def gnuastro(image, compact=None):
    d = desk(GNUASTRO[0])
    try:
        commands = gnuastro_commands(image, GNUASTRO[0], 4, compact)
        try:
            run(commands[-3], d) if not compact else [run(c, d) for c in commands[:2]]
        except RuntimeError:
            # In a crowded field it asks for smaller tiles.
            commands = gnuastro_commands(image, GNUASTRO[0], 4, compact, ["--tilesize=20,20"])
            [run(c, d) for c in commands[:-2]]
        [run(c, d) for c in commands[-2:]]
        with fits.open(d + "/cat.fits") as f:
            # An object without clumps counts as one source.
            tables = [f[1].data[f[1].data["NUM_CLUMPS"] == 0]] + ([f[2].data] if len(f) > 2 else [])
            get = lambda *names: np.concatenate([np.array(t[next(n for n in names if n in t.names)], float) for t in tables])
            c = {"x": get("X"), "y": get("Y"), "flux": get("SUM"), "error": get("SUM_ERROR", "SUM-ERROR")}
            # Those without a place in the catalogue cannot be compared.
            c = {k: v[np.isfinite(c["x"])] for k, v in c.items()}
            return c | {"place": c["x"] * np.nan}
    finally:
        shutil.rmtree(d)


# --- Sources of known place and flux ----------------------------------------------------------------------------------
NODES = (np.array([-0.3873, 0, 0.3873]), np.array([5, 8, 5]) / 18)


def moffat(p, x0, y0, x, y):
    """Light of a star in each pixel, summed over the area of the pixel."""
    a, b, e1, e2 = p
    out = 0
    for dx, wx in zip(*NODES):
        for dy, wy in zip(*NODES):
            u, v = x + dx - x0, y + dy - y0
            out = out + wx * wy * (1 + ((1 + e1) * u * u + (1 - e1) * v * v + 2 * e2 * u * v) / a**2) ** -b
    return out * (b - 1) / (np.pi * a * a) * np.sqrt(max(1 - e1 * e1 - e2 * e2, 1e-3))


def width(p):
    # The pixel widens it a bit.
    return np.hypot(2 * p[0] * np.sqrt(2 ** (1 / p[1]) - 1), FWHM / 12**0.5)


def stars_of(d, c, limit):
    """The usual shape of the bright lonely stars of an image."""
    good = (c["flags"] == 0) & (c["flux"] > 100 * c["error"]) & (c["fwhm"] > 0.8)
    order = np.argsort(-c["flux"] * good)
    m = np.median(c["fwhm"][order[:80]])
    r, shapes = int(3 * m) + 3, []
    y, x = np.mgrid[-r : r + 1, -r : r + 1]
    for i in order[: good.sum()]:
        xi, yi = round(c["x"][i] - 1), round(c["y"][i] - 1)
        near = (c["x"] - c["x"][i]) ** 2 + (c["y"] - c["y"][i]) ** 2 < (3 * m) ** 2
        s = d[max(yi - r, 0) : yi + r + 1, max(xi - r, 0) : xi + r + 1].astype(float)
        if abs(c["fwhm"][i] / m - 1) > 0.15 or near.sum() > 1 or s.shape != x.shape or not np.isfinite(s).all() or s.max() > limit:
            continue
        over = abs(s - np.median(s))
        weight, level, flux = 1 / np.sqrt(np.median(over) ** 2 * 2.2 + over * 0.2 + 1e-12), np.median(abs(s)), c["flux"][i]
        shape = lambda q: (abs(q[0]) + 0.1, 1.2 + abs(q[1]), np.tanh(q[2]), np.tanh(q[3]))
        miss = lambda q: ((q[4] * flux * moffat(shape(q), q[5], q[6], x, y) + q[7] * level - s) * weight).ravel()
        shapes.append(shape(least_squares(miss, [m * 0.8, 1.8, 0, 0, 1, c["x"][i] - 1 - xi, c["y"][i] - 1 - yi, 1], max_nfev=60).x))
        if len(shapes) == 25:
            break
    return np.median(shapes, 0)


def put(d, p, x, y, flux, gain, r, image=None):
    h, w = d.shape
    reach, xi, yi = int(7 * width(p)) + 3, round(x), round(y)
    a, b, c, e = max(yi - reach, 0), min(yi + reach + 1, h), max(xi - reach, 0), min(xi + reach + 1, w)
    yy, xx = np.mgrid[a:b, c:e]
    light = flux * (moffat(p, x, y, xx, yy) if image is None else image(xx, yy))
    d[a:b, c:e] += r.poisson(np.maximum(light, 0) * gain) / gain if gain else light


def save(name, d, negative, header, **truth):
    for kind, data in (("with", d), ("negative", negative)):
        fits.PrimaryHDU(data.astype("f4"), header).writeto(WORK / f"{name}.{kind}.fits", overwrite=True)
    return {"name": name, **truth}


def inject(path, seed=1):
    """Puts stars like its own in an image: alone, in pairs and at the edges. Fluxes are in S/N of an ideal detection."""
    with fits.open(path) as f:
        header, d = f[0].header, f[0].data.astype("f4")
    h, w = d.shape
    c = sextractor(path, 1.5)
    counts = "nanomagg" not in header.get("BUNIT", "")
    gain = header.get("GAIN", header.get("CELL.GAIN", 0)) if counts else 0
    p = stars_of(d, c, 0.6 * header.get("SATURATE", 1e30))
    fw, s = width(p), d[np.isfinite(d)][::37]
    for _ in range(8):
        sky, noise = np.median(s), 1.4826 * np.median(abs(s - np.median(s)))
        s = s[abs(s - sky) < 3 * noise]
    unit = 2 * np.sqrt(np.pi) * fw / FWHM * noise
    r, out, step = np.random.default_rng(seed), [], max(int(6 * fw) + 14, 36)
    free = lambda x, y, k: ((c["x"] - 1 - x) ** 2 + (c["y"] - 1 - y) ** 2).min() > (k * fw) ** 2
    data = lambda x, y: np.isfinite(d[int(np.clip(y, 3, h - 4)) - 3 :][:7, int(np.clip(x, 3, w - 4)) - 3 :][:, :7]).all()
    for gy in range(step, h - step, step):
        for gx in range(step, w - step, step):
            x, y = gx + r.uniform(-0.2, 0.2) * step, gy + r.uniform(-0.2, 0.2) * step
            if r.random() < 0.35 or not free(x, y, 2) or not data(x, y):
                continue
            if r.random() < 0.15:
                sn, angle, far = 10 ** r.uniform(1.3, 2.3), r.uniform(0, 2 * np.pi), r.uniform(0.8, 3)
                out.append((x, y, sn, 1, far))
                x, y = x + far * fw * np.cos(angle), y + far * fw * np.sin(angle)
                out.append((x, y, sn * 10 ** (-0.4 * r.uniform(0, 2)), 2, far))
            else:
                out.append((x, y, 10 ** r.uniform(np.log10(2.5), np.log10(400)), 0, 0))
    for k in range(60):
        e, t = r.uniform(-0.4, 2 * fw), r.uniform(20, min(h, w) - 20)
        x, y = [(e, t), (w - 1 - e, t), (t, e), (t, h - 1 - e)][k % 4]
        if free(x, y, 3) and data(x, y):
            out.append((x, y, 10 ** r.uniform(1, 2.3), 3, 0))
    negative = 2 * sky - d
    for x, y, sn, *_ in out:
        put(d, p, x, y, sn * unit, gain, r)
    return save(Path(path).name.removesuffix(".fits"), d, negative, header, put=np.array(out), unit=unit, fwhm=fw, gain=gain)


def made(kind, side=2048):
    """Images made from nothing. The false ones are counted in another with the same sky and no sources."""
    r = np.random.default_rng(7)
    p, noise, gain = (3.0, 3.0, 0, 0), 5.0, 2.0
    fw = width(p)
    y, x = np.mgrid[:side, :side]
    sky = 100.0 + 0 * x
    if kind == "slopes":
        sky = 100 + 0.2 * x + 800 * np.exp(-((x - 900) ** 2 + (y - 1200) ** 2) / 2 / 300**2)
    if kind == "few counts":
        sky, noise, gain = 2.0 + 0 * x, 2**0.5, 1.0

    def empty():
        if kind == "few counts":
            return r.poisson(sky).astype(float)
        n = r.normal(0, noise, sky.shape)
        if kind == "smoothed":
            n = gaussian_filter(n, 0.8)
            n *= noise / n.std()
        return sky + n

    d, negative, out = empty(), empty(), []
    unit = 2 * np.sqrt(np.pi) * fw / FWHM * noise
    n = {"pure noise": 0, "almost empty": 3}.get(kind, 38)
    for a in range(n):
        for b in range(n):
            x0, y0 = ((v + 0.5 + r.uniform(-0.25, 0.25)) * side / n for v in (a, b))
            sn = 10 ** r.uniform(np.log10(10 if n == 3 else 3), np.log10(400))
            image = None
            # Among the galaxies there are stars too: the program needs them to know how a star is.
            if kind == "galaxies" and (a + b) % 5:
                size, thin, turn = r.uniform(0.4, 1.2) * fw / 1.68, r.uniform(0.3, 1), r.uniform(0, np.pi)

                def image(xx, yy):
                    fine = np.arange(-24, 24, 0.25) + 0.125
                    u, v = np.meshgrid(fine, fine)
                    s, c = np.sin(turn), np.cos(turn)
                    disc = np.exp(-np.hypot(u * c + v * s, (v * c - u * s) / thin) / size)
                    ex, ey = np.append(xx[0] - 0.5, xx[0][-1] + 0.5), np.append(yy[:, 0] - 0.5, yy[-1, 0] + 0.5)
                    binned = np.histogram2d((y0 + v).ravel(), (x0 + u).ravel(), [ey, ex], weights=disc.ravel())[0]
                    return gaussian_filter(binned / disc.sum(), fw / FWHM)

            put(d, p, x0, y0, sn * unit, gain, r, image)
            out.append((x0, y0, sn, 0 if image is None else 4, 0))
    header = fits.Header({"GAIN": gain})
    out = np.array(out).reshape(-1, 5)
    return save(kind.replace(" ", "_"), d, negative, header, put=out, unit=unit, fwhm=fw, gain=gain)


# --- Scores -----------------------------------------------------------------------------------------------------------
def match(c, x, y, radius):
    """The detection of each source. One detection serves one source, and the nearest pairs go first."""
    found = np.full(len(x), -1)
    if not len(c["x"]) or not len(x):
        return found
    far, who = cKDTree(np.c_[c["x"] - 1, c["y"] - 1]).query(np.c_[x, y], k=[1, 2, 3])
    used = set()
    for flat in np.argsort(far, axis=None):
        i, k = np.unravel_index(flat, far.shape)
        if far[i, k] > radius:
            break
        if found[i] < 0 and who[i, k] not in used:
            found[i] = who[i, k]
            used.add(who[i, k])
    return found


def spread(v):
    return (np.percentile(v, 84.13) - np.percentile(v, 15.87)) / 2 if len(v) > 7 else np.nan


def score(t):
    name, out, fw = t["name"], t["put"], t["fwhm"]
    x, y, sn, kind, far = out.T
    area = 5 if fw > 2.5 else 3
    star = max(1.5, round(fw, 1))
    programs = [("astrocrab", s, lambda f, s=s: ours(f, s)) for s in (3.5, 4, 4.5, 5)]
    programs += [("SExtractor", s, lambda f, s=s: sextractor(f, s, area, t["gain"])) for s in (1, 1.5, 2, 3)]
    programs += [("Gnuastro", "usual", gnuastro), ("Gnuastro", "compact", lambda f: gnuastro(f, star))]
    edges = [3, 4, 5, 6, 8, 12, 30, 400]
    print(f"\n## {name}: {len(out)} sources put in, stars of {fw:.1f} pixels\n")
    print("| Program | Threshold | False | Found, % at S/N " + " | ".join(f"{a}-{b}" for a, b in zip(edges, edges[1:])) + " | Pairs at 1.2-2 | 2-3 | Edge |")
    print("|---" * (len(edges) + 5) + "|")
    percent = lambda ok: f"{100 * ok.mean():.0f}" if len(ok) else "-"
    lines = []
    for program, setting, go in programs:
        try:
            c, negative = go(WORK / f"{name}.with.fits"), go(WORK / f"{name}.negative.fits")
        except RuntimeError as e:
            print(f"| {program} | {setting} | {str(e).splitlines()[0][:90]} |")
            continue
        false = str(len(negative["x"]))
        if "marked" in negative:
            false += f" ({(~negative['marked']).sum()} without marks)"
        i = match(c, x, y, 0.6 * fw + 0.3)
        ok = i >= 0
        single = (kind == 0) | (kind == 4)
        first = np.flatnonzero(kind == 1)
        both = lambda a, b: percent((ok[first] & ok[first + 1])[(far[first] >= a) & (far[first] < b)])
        row = [percent(ok[single & (sn >= a) & (sn < b)]) for a, b in zip(edges, edges[1:])]
        print(f"| {program} | {setting} | {false} | " + " | ".join(row) + f" | {both(1.2, 2)} | {both(2, 3)} | {percent(ok[kind == 3])} |")
        if setting in (4.5, 1.5, "usual", "compact"):
            for a, b in ((5, 10), (10, 30), (30, 100), (100, 400)):
                s = np.flatnonzero(single & ok & (sn >= a) & (sn < b))
                if len(s) > 7:
                    j, flux = i[s], sn[s] * t["unit"]
                    off, pull = np.r_[c["x"][j] - 1 - x[s], c["y"][j] - 1 - y[s]], (c["flux"][j] - flux) / c["error"][j]
                    lines.append(f"| {program} {setting} | {a}-{b} | {100 * np.median(c['flux'][j] / flux - 1):+.1f} | {100 * spread(c['flux'][j] / flux):.1f} | {spread(pull):.2f} | {spread(off):.3f} | {spread(off / np.r_[c['place'][j], c['place'][j]]):.2f} |")
    if lines:
        print("\n| Program | S/N | Flux, median error % | its spread % | over its error | Position, spread in pixels | over its error |\n|---|---|---|---|---|---|---|")
        print("\n".join(lines))
    sys.stdout.flush()


def outside(path, minutes, faintest):
    header = fits.getheader(path)
    w, side = WCS(header), (header["NAXIS1"], header["NAXIS2"])
    ra, dec = w.all_pix2world(side[0] / 2, side[1] / 2, 1)
    kept = WORK / f"{Path(path).name}.ps1.npy"
    if not kept.exists():
        for server in ("vizier.cfa.harvard.edu", "vizier.cds.unistra.fr"):
            url = f"https://{server}/viz-bin/asu-tsv?-source=II/349/ps1&-c={ra:.5f}%20{dec:+.5f}&-c.rm={minutes}&-out.max=400000&-out=RAJ2000,DEJ2000,rmag&rmag=%3C{faintest}&Nd=%3E2"
            text = subprocess.run(["curl", "-sS", "--max-time", "90", url], capture_output=True, text=True).stdout
            rows = [l.split("\t") for l in text.splitlines() if l[:1].isdigit() and l.count("\t") == 2]
            if len(rows) > 10:
                break
        else:
            sys.exit("VizieR gave no catalogue")
        np.save(kept, [[float(c.strip() or "nan") for c in r] for r in rows])
    known = np.load(kept)
    x, y = w.all_world2pix(known[:, 0], known[:, 1], 0)
    centre, radius = (side[0] / 2, side[1] / 2), minutes * 60 / np.sqrt(abs(np.linalg.det(w.pixel_scale_matrix))) / 3600 - 10
    near, inside = cKDTree(np.c_[x, y]), np.hypot(x - centre[0], y - centre[1]) < radius
    x, y, mag = x[inside], y[inside], known[inside, 2]
    edges = [e for e in (14, 17, 18, 19, 20, 20.5, 21, 21.5, 22) if e <= faintest]
    print(f"\n## {Path(path).name} against {inside.sum()} sources of Pan-STARRS\n")
    print("| Program | Threshold | Sources | In Pan-STARRS, % | Found, % at r " + " | ".join(f"{a}-{b}" for a, b in zip(edges, edges[1:])) + " | Flux scatter, mag |")
    print("|---" * (len(edges) + 4) + "|")
    gain = header.get("GAIN", 0)
    programs = [("astrocrab", s, lambda s=s: ours(path, s)) for s in (4, 5)] + [("SExtractor", s, lambda s=s: sextractor(path, s, 3, gain)) for s in (1, 1.5, 3)]
    for program, setting, go in programs + [("Gnuastro", "usual", lambda: gnuastro(path)), ("Gnuastro", "compact", lambda: gnuastro(path, 2.0))]:
        try:
            c = go()
        except RuntimeError as e:
            print(f"| {program} | {setting} | {str(e).splitlines()[0][:90]} |")
            continue
        here = np.hypot(c["x"] - 1 - centre[0], c["y"] - 1 - centre[1]) < radius - 3
        real = near.query(np.c_[c["x"] - 1, c["y"] - 1][here])[0] < 1.5
        i = match(c, x, y, 1.5)
        s = np.flatnonzero((i >= 0) & (mag > 16) & (mag < 19))
        s = s[c["flux"][i[s]] > 0]
        row = [f"{100 * (i[(mag >= a) & (mag < b)] >= 0).mean():.0f}" for a, b in zip(edges, edges[1:])]
        print(f"| {program} | {setting} | {here.sum()} | {100 * real.mean():.1f} | " + " | ".join(row) + f" | {spread(mag[s] + 2.5 * np.log10(c['flux'][i[s]])):.3f} |", flush=True)


# --- Speed ------------------------------------------------------------------------------------------------------------
def timed(commands, d, stdout, watch=False):
    """Seconds of each command and, last, those of processor of all. With `watch`, the most memory that one of them had, in MB, instead."""
    times, memory, before = [], 0, os.times()
    for c in commands:
        start = time.perf_counter()
        p = subprocess.Popen([str(x) for x in c], cwd=d, stdout=stdout, stderr=subprocess.DEVNULL)
        while watch and p.poll() is None:
            try:
                status = Path(f"/proc/{p.pid}/status").read_text()
                memory = max(memory, int(status.split("VmHWM:")[1].split()[0]) / 1024)
            except (OSError, IndexError):
                pass
            time.sleep(0.001)
        if p.wait():
            raise RuntimeError(f"{Path(c[0]).name} failed")
        times.append(time.perf_counter() - start)
    after = os.times()
    return memory if watch else times + [after.children_user + after.children_system - before.children_user - before.children_system]


def quiet(cores, most=15):
    """Waits until that many cores are free. It says whether that came."""
    end = time.time() + most
    look = lambda: [int(v) for v in Path("/proc/stat").read_text().split("\n")[0].split()[1:]]
    while time.time() < end:
        a = look()
        time.sleep(0.4)
        d = [y - x for x, y in zip(a, look())]
        if (d[3] + d[4]) / sum(d) * os.cpu_count() > cores:
            return True
    return False


def sized(path, side):
    """A square cut, or the image repeated in a mirror up to that size."""
    with fits.open(path) as f:
        header, d = f[0].header, f[0].data.astype("f4")
    out = WORK / f"{Path(path).name.removesuffix('.fits')}.{side}.fits"
    if side > min(d.shape):
        d = np.pad(d, [(0, max(side - n, 0)) for n in d.shape], mode="reflect") if side < 2 * min(d.shape) else np.tile(np.block([[d, d[:, ::-1]], [d[::-1], d[::-1, ::-1]]]), (side // (2 * min(d.shape)) + 1,) * 2)
    fits.PrimaryHDU(d[:side, :side], header).writeto(out, overwrite=True)
    return out


def speed(few, many, sizes=(1024, 3072, 8192), threads=(1, 8), runs=10):
    runs, sizes = int(os.environ.get("RUNS", runs)), [int(s) for s in os.environ.get("SIZES", "").split()] or sizes
    print("| Image | Threads | Program | Median s | Fastest-slowest | Processor s | Memory MB | Times astrocrab | Steps, s |\n|---|--:|---|--:|---|--:|--:|--:|---|")
    for side in sizes:
        for kind, path in (("few", few), ("many", many)):
            if kind not in os.environ.get("KINDS", "few many"):
                continue
            image = sized(path, side)
            for n in threads:
                programs, desks = {"astrocrab": [[OURS, "detect", image, "--threads", n]]}, {None: desk()}
                # In a crowded field Gnuastro stops with its usual options: these are the ones that let it finish.
                tiles = ["--tilesize=20,20", "--interpnumngb=3", "--meanmedqdiff=0.02"] if side > 1500 else ["--tilesize=15,15"]
                full, quick = ((tiles, ["--minnumfalse=40"] * (side < 1500)), tiles[:1]) if kind == "many" else ((), ())
                for where in GNUASTRO:
                    desks[where] = desk(where)
                    label = f"Gnuastro {Path(where).parent.name}"
                    programs[label] = gnuastro_commands(image, where, n, None, *full)
                    programs[label + ", quick way"] = quick_commands(image, where, n, quick)
                d = desks[None]
                home = lambda c: next((desks[w] for w in GNUASTRO if str(c[-1][0]).startswith(w)), d)
                programs["SExtractor"] = [sextractor_command(image, d, 1.5) + ["-NTHREADS", n]]
                all_times = {p: [] for p in programs}
                memory, broken, noisy = {}, {}, 0
                try:
                    # One of each, again and again: whatever else the computer does falls on all of them.
                    # The slow ones do not need as many runs: they stop after two minutes, but never before three, or five minutes.
                    for k in range(runs + 1):
                        for p, commands in programs.items():
                            spent = sum(sum(t[:-1]) for t in all_times[p])
                            if p in broken or spent > (120 if len(all_times[p]) >= 3 else 300):
                                continue
                            noisy += not quiet(int(n) + 1)
                            with open(Path(d, "out.csv"), "wb") as out:
                                try:
                                    t = timed(commands, home(commands), out, watch=not k)
                                except RuntimeError as e:
                                    broken[p] = str(e)
                                    continue
                            # The first round warms up and looks at the memory.
                            if k:
                                all_times[p].append(t)
                            else:
                                memory[p] = t
                finally:
                    [shutil.rmtree(x) for x in desks.values()]
                whole = {p: [sum(t[:-1]) for t in v] for p, v in all_times.items() if v}
                base = statistics.median(whole["astrocrab"])
                for p, v in whole.items():
                    middle = statistics.median(v)
                    steps = " + ".join(f"{statistics.median(s):.2f}" for s in list(zip(*all_times[p]))[:-1]) if len(programs[p]) > 1 else ""
                    print(f"| {side}, {kind} | {n} | {p} ({len(v)}) | {middle:.3f} | {min(v):.3f}-{max(v):.3f} | {statistics.median(t[-1] for t in all_times[p]):.2f} | {memory[p]:.0f} | {middle / base:.1f} | {steps} |", flush=True)
                for p, e in broken.items():
                    print(f"| {side}, {kind} | {n} | {p} | {e} |")
                if noisy:
                    print(f"{side}, {kind}, {n} threads: {noisy} runs had fewer free cores than they needed", file=sys.stderr)
            image.unlink()


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["quality", *images] if images:
            for i in images:
                score(inject(Path(i).resolve()))
        case ["made"]:
            for k in ("pure noise", "almost empty", "stars", "slopes", "smoothed", "few counts", "galaxies"):
                score(made(k))
        case ["outside", image, minutes, faintest]:
            outside(Path(image).resolve(), float(minutes), float(faintest))
        case ["speed", few, many]:
            speed(Path(few).resolve(), Path(many).resolve())
        case _:
            sys.exit(__doc__)
