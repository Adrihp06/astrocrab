#!/usr/bin/env python3
"""Writes a small, repeatable set of FITS pairs for `astrocrab compare`, and EXPECTED.md saying what each must give.

  compare_examples.py [OUTDIR]        default ~/.cache/astrocrab-work/stage-5/examples

Everything is simulated here, in plain Python, from a seed: the truth (positions on a tangent plane, fluxes, widths) is
written by this script and not by the program under test. What is simulated, said once: stars and the galaxy are Gaussians
(the galaxy is four elliptical ones, so a change of seeing adds exactly the variance of the PSF), the noise is white
Gaussian, nothing is a real observation. The images differ in sky level, gradient, flux scale, seeing and pointing."""
import array, math, os, random, sys
from pathlib import Path
WORKBASE = Path(os.environ.get("ASTROCRAB_WORK", Path.home() / ".cache/astrocrab-work"))

OUT = Path(sys.argv[1]) if len(sys.argv) > 1 and not sys.argv[1].startswith('--') else WORKBASE / "stage-5/examples"
SIZE = 256
CRVAL = (150.0, 2.2)
SATURATE = 60000.0

# Truth, on a tangent plane in arcseconds (east, north), with fluxes in "reference counts".
rng = random.Random(20261226)
STARS = [(rng.uniform(-60, 60), rng.uniform(-60, 60), 10 ** rng.uniform(3.0, 4.6)) for _ in range(45)]
GALAXY = (-8.0, 5.0, 1.2e5, 0.55, 35.0)  # xi, eta, flux, axis ratio, position angle
# Four Gaussians that make a disc: (sigma in arcsec, share of the flux)
DISC = [(1.6, 0.35), (3.2, 0.35), (5.5, 0.2), (9.0, 0.1)]
FAINT = [(rng.uniform(-60, 60), rng.uniform(-60, 60), 10 ** rng.uniform(2.2, 2.6)) for _ in range(12)]
TRANSIENT_OFFSET = (4.5, -3.0)  # from the middle of the galaxy, arcsec


def card(k, v, c=""):
    if isinstance(v, bool):
        v = "T" if v else "F"
    elif isinstance(v, str):
        v = "'%-8s'" % v.replace("'", "''")
    elif isinstance(v, float):
        v = "%.12E" % v
    return ("%-8s= %20s%s" % (k, v, (" / " + c) if c else "")).ljust(80)[:80]


def write(path, px, cards):
    head = [card("SIMPLE", True), card("BITPIX", -32), card("NAXIS", 2), card("NAXIS1", SIZE), card("NAXIS2", SIZE)] + cards
    head.append("END".ljust(80))
    h = "".join(head).encode()
    h += b" " * (-len(h) % 2880)
    a = array.array("f", px)
    if sys.byteorder == "little":
        a.byteswap()
    body = a.tobytes()
    body += b"\0" * (-len(body) % 2880)
    Path(path).write_bytes(h + body)


def render(seed, fwhm, sky, gradient, scale, noise, shift, filt, date, flux_scale, with_transient=0.0, wcs_error=(0.0, 0.0),
           nan_edge=0, saturate=True, pixel=0.5):
    """One image. `shift` moves the pointing by pixels; `wcs_error` is a wrong CRPIX in the header only."""
    r = random.Random(seed)
    sig = fwhm / 2.3548 * pixel  # arcsec
    px = [sky] * (SIZE * SIZE)
    cx = cy = SIZE / 2 + 0.5
    # pixel of a tangent-plane point: east is to the left
    def pix(xi, eta):
        return cx + shift[0] - xi / pixel, cy + shift[1] + eta / pixel

    def gauss(xi, eta, flux, s_major, s_minor, pa_deg):
        x0, y0 = pix(xi, eta)
        # covariance on the sky, then in pixels (east is -x)
        t = math.radians(pa_deg)
        a2, b2 = s_major**2 + sig**2, s_minor**2 + sig**2
        sxx = a2 * math.sin(t) ** 2 + b2 * math.cos(t) ** 2  # east
        syy = a2 * math.cos(t) ** 2 + b2 * math.sin(t) ** 2  # north
        sxy = (a2 - b2) * math.sin(t) * math.cos(t)
        # in pixels: x = -east/pixel, y = north/pixel
        cxx, cyy, cxy = sxx / pixel**2, syy / pixel**2, -sxy / pixel**2
        det = cxx * cyy - cxy**2
        amp = flux / (2 * math.pi * math.sqrt(det))
        reach = int(4.5 * math.sqrt(max(cxx, cyy))) + 1
        for j in range(max(0, int(y0) - reach), min(SIZE, int(y0) + reach + 1)):
            for i in range(max(0, int(x0) - reach), min(SIZE, int(x0) + reach + 1)):
                dx, dy = (i + 1) - x0, (j + 1) - y0
                q = (cyy * dx * dx - 2 * cxy * dx * dy + cxx * dy * dy) / det
                if q < 40:
                    px[j * SIZE + i] += amp * math.exp(-q / 2)

    for xi, eta, f in STARS + FAINT:
        gauss(xi, eta, f * flux_scale, 0.0, 0.0, 0.0)
    gx, ge, gf, q, pa = GALAXY
    for s, share in DISC:
        gauss(gx, ge, gf * share * flux_scale, s, s * q, pa)
    if with_transient:
        gauss(gx + TRANSIENT_OFFSET[0], ge + TRANSIENT_OFFSET[1], with_transient, 0.0, 0.0, 0.0)
    for j in range(SIZE):
        for i in range(SIZE):
            px[j * SIZE + i] += gradient * ((i - SIZE / 2) + (j - SIZE / 2)) / SIZE + r.gauss(0, noise)
    if nan_edge:
        for j in range(SIZE):
            for i in range(SIZE - nan_edge, SIZE):
                px[j * SIZE + i] = float("nan")
    cards = [
        card("CTYPE1", "RA---TAN"), card("CTYPE2", "DEC--TAN"),
        card("CRVAL1", CRVAL[0]), card("CRVAL2", CRVAL[1]),
        card("CRPIX1", cx + shift[0] + wcs_error[0]), card("CRPIX2", cy + shift[1] + wcs_error[1]),
        card("CD1_1", -pixel / 3600.0), card("CD1_2", 0.0), card("CD2_1", 0.0), card("CD2_2", pixel / 3600.0),
        card("FILTER", filt), card("DATE-OBS", date), card("EXPTIME", 60.0),
        card("BUNIT", "counts"),
    ]
    if saturate:
        cards.append(card("SATURATE", SATURATE))
    return px, cards


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    # Reference: sharp, low sky, flux scale 1, pointing at the origin.
    ref_kw = dict(fwhm=2.6, sky=80.0, gradient=0.0, scale=1.0, noise=2.5, shift=(0.0, 0.0), filt="r", date="2026-03-01T03:00:00",
                  flux_scale=1.0)
    # Science: broader, higher sky with a gradient, 2.4 times the flux, pointed 0.7 and -0.45 pixels away.
    sci_kw = dict(fwhm=3.4, sky=300.0, gradient=4.0, scale=1.0, noise=4.0, shift=(0.7, -0.45), filt="r",
                  date="2026-03-14T03:00:00", flux_scale=2.4)
    px, c = render(11, **ref_kw)
    write(OUT / "reference.fits", px, c)
    write(OUT / "reference_copy.fits", px, c)
    px, c = render(12, **sci_kw, with_transient=15000.0)
    write(OUT / "science.fits", px, c)
    px, c = render(13, **sci_kw)
    write(OUT / "science_no_transient.fits", px, c)
    # The header is wrong by 1.8 pixels: the stars say where the pixels point.
    px, c = render(12, **sci_kw, with_transient=15000.0, wcs_error=(1.8, -1.3))
    write(OUT / "science_wcs_off.fits", px, c)
    # Same sky in another band.
    px, c = render(14, **{**ref_kw, "filt": "g"})
    write(OUT / "reference_g.fits", px, c)
    # A border without data in the science image.
    px, c = render(12, **sci_kw, with_transient=15000.0, nan_edge=14)
    write(OUT / "science_edge.fits", px, c)
    # A reference that covers only part of the science image: its pointing is 90 pixels away.
    px, c = render(15, **{**ref_kw, "shift": (90.0, 0.0)})
    write(OUT / "reference_partial.fits", px, c)
    # A reference of another place altogether: no star in common.
    global STARS, FAINT, GALAXY
    keep = (STARS, FAINT, GALAXY)
    r2 = random.Random(777)
    STARS = [(r2.uniform(-60, 60), r2.uniform(-60, 60), 10 ** r2.uniform(3.0, 4.6)) for _ in range(45)]
    FAINT = []
    GALAXY = (30.0, -30.0, 8e4, 0.8, 10.0)
    px, c = render(16, **ref_kw)
    write(OUT / "reference_elsewhere.fits", px, c)
    STARS, FAINT, GALAXY = keep
    # A galaxy-only catalogue for the association test (RA, Dec of the galaxy centre and of the injected star).
    cdelt = 0.5 / 3600.0
    def sky(xi, eta):
        return (CRVAL[0] + xi / 3600.0 / math.cos(math.radians(CRVAL[1])), CRVAL[1] + eta / 3600.0)
    ra, dec = sky(GALAXY[0], GALAXY[1])
    (OUT / "catalogue_galaxy.csv").write_text("name,ra,dec,kind,diameter_arcmin\nSimulated host galaxy,%.7f,%.7f,galaxy,0.4\n" % (ra, dec))
    # Independent null pairs (no transient, own noise, own seeing and sky) for the contamination measurement:
    #   compare_examples.py OUTDIR --nulls N
    if "--nulls" in sys.argv:
        n = int(sys.argv[sys.argv.index("--nulls") + 1])
        (OUT / "nulls").mkdir(exist_ok=True)
        for k in range(n):
            q = random.Random(9000 + k)
            rk = {**ref_kw, "fwhm": q.uniform(2.2, 3.0), "sky": q.uniform(60, 120), "noise": q.uniform(2.0, 3.2)}
            sk = {**sci_kw, "fwhm": q.uniform(3.0, 4.2), "sky": q.uniform(200, 400), "noise": q.uniform(3.2, 5.0),
                  "gradient": q.uniform(0, 8), "shift": (q.uniform(-1.5, 1.5), q.uniform(-1.5, 1.5)), "flux_scale": q.uniform(1.8, 3.0)}
            px, c = render(1000 + k, **rk)
            write(OUT / "nulls" / ("reference_%02d.fits" % k), px, c)
            px, c = render(2000 + k, **sk)
            write(OUT / "nulls" / ("science_%02d.fits" % k), px, c)
    (OUT / "EXPECTED.md").write_text(EXPECTED)
    print(OUT)


EXPECTED = """# Expected results of `astrocrab compare` on these files

Every image is simulated by scripts/compare_examples.py (see its header). Run from this folder:

    B=astrocrab
    $B compare science.fits reference.fits --output out --stamps 63
    $B compare reference.fits reference_copy.fits --json
    $B compare science_no_transient.fits reference.fits
    $B compare science_wcs_off.fits reference.fits
    $B compare science.fits reference_g.fits
    $B compare science_edge.fits reference.fits
    $B compare science.fits reference_partial.fits
    $B compare science.fits reference_elsewhere.fits
    $B compare science.fits reference.fits --catalogue catalogue_galaxy.csv
    $B compare science_no_transient.fits reference.fits --inject-random 12 --seed 3

| Command | Expected |
|---|---|
| science vs reference | exit 0 or 2; one positive residual on the galaxy, 4.5 arcsec east and 3 arcsec south of its centre, flux 15000 +- a few percent (science units), flagged `on_reference_source` and not removed; the listing at 5 sigma also shows 1 negative residual at -4.92 sigma (x 150.68, y 32.59), observed in the run of the kit as distributed and left as measured, not tuned away |
| reference vs reference_copy | no residual, difference exactly zero, but exit 2 with `same_exposure_suspected`, adequacy `poor`: the same exposure validates nothing about depth or change |
| science_no_transient vs reference | no residual of either sign |
| science_wcs_off vs reference | the WCS offset of 2.2 pixels is found from the stars and corrected; the same residual |
| science vs reference_g | refused (exit 4): different bands; with --allow-different-bands it runs with exit 2 |
| science_edge vs reference | no residual along the 14-pixel border without data |
| science vs reference_partial | exit 2: partial overlap said, with the fraction compared |
| science vs reference_elsewhere | exit 4: registration failed, no stars in common |
| with --catalogue catalogue_galaxy.csv | the residual is listed with the galaxy as an association, and it is still there |
"""

main()
