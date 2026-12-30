"""Independent offline checks of drizzle, sky mapping, noise and selection.
Requires NumPy and Astropy. All generated images are removed on exit.
"""
from argparse import ArgumentParser
import hashlib
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

import numpy as np
from astropy.io import fits
from astropy.wcs import WCS


def footprints(size, phase, scale, side):
    # Dense projection for a small test. Rows are output cells, columns are
    # detector pixels. This also covers drop edges and overlapping bad pixels.
    boundaries = np.arange(size * scale + 1)[:, None] / scale
    centres = np.arange(size) + .5 - phase
    return np.diff(np.clip((boundaries - centres) / side + .5, 0, 1), axis=0)


def verify(work, binary):
    def stack(paths, name, *options):
        result = subprocess.run([binary, "stack", *paths, "--threads", "1",
                                 "-o", name, "--json", *options],
                                cwd=work, text=True, capture_output=True)
        if result.returncode:
            raise RuntimeError(result.stderr + result.stdout)
        return json.loads(result.stdout)

    files = {}

    def add(name, image, hdr):
        f = work / name
        fits.writeto(f, image.astype("f4"), hdr)
        files[f] = hashlib.sha256(f.read_bytes()).digest()

    rng = np.random.default_rng(744937)
    h, w = 88, 96
    y, x = np.indices((h, w))
    header = fits.Header(dict(BUNIT="ADU", FILTER="g", EXPTIME=12.,
                              CRPIX1=48.2, CRPIX2=44.5, CRVAL1=128.1, CRVAL2=56.,
                              CD1_1=-.0001, CD1_2=1.e-5, CD2_1=1.e-5, CD2_2=.0001,
                              CTYPE1="RA---TAN", CTYPE2="DEC--TAN"))
    shifts = [(0., 0.), (.5, .5), (0., .5), (.5, 0.), (-.24, 1.37), (1.17, -.51)]
    frames = []
    paths = []
    for i, (dx, dy) in enumerate(shifts):
        hdr = header.copy()
        hdr["CRPIX1"] += dx
        hdr["CRPIX2"] += dy
        signal = 500 * np.exp(-((x - 37.7 - dx)**2 + (y - 31.7 - dy)**2) / 8.)
        signal[6:10, i+3:i+12] = np.nan
        name = f"field{i}.fits"
        paths.append(name)
        frames.append(signal.astype("f4"))
        add(name, signal, hdr)
    results = []
    for scale, side, n in [(2, .8, 4), (3, .73, 6), (4, .31, 6), (2, 1., 6)]:
        out = f"d{scale}-{side}.fits"
        report = stack(paths[:n], out, "--align", "wcs", "--pixfrac", str(side),
                       "--drizzle", str(scale), "--min-count", "1")
        sum_image, weight, count = np.zeros((3, h*scale, w*scale))
        for i, (dx, dy) in enumerate(shifts[:n]):
            np.testing.assert_allclose(report["inputs"][i]["applied_px"], [-dx, -dy], atol=2.e-6)
            a = footprints(h, dy, scale, side)
            b = footprints(w, dx, scale, side)
            gain = a @ np.isfinite(frames[i]) @ b.T
            count += gain > 1e-10
            weight += gain
            sum_image += a @ np.nan_to_num(frames[i]) @ b.T
        expected = np.divide(sum_image, weight * scale**2, where=(count > 0),
                             out=np.full_like(sum_image, np.nan))
        with fits.open(work / out) as hdus:
            np.testing.assert_array_equal(hdus[1].data, count)
            np.testing.assert_allclose(hdus[2].data, weight, atol=1e-6)
            np.testing.assert_allclose(hdus[0].data, expected, atol=5e-5, rtol=2e-6)
            coords = rng.random((300, 2)) * np.array([w, h]) + .5
            sky = WCS(header).all_pix2world(coords, 1)
            err = max(float(np.max(np.abs(WCS(plane.header).all_world2pix(sky, 1)
                                          - ((coords - .5) * scale + .5)))) for plane in hdus)
            assert err < .00001
            flux = float(np.nansum(hdus[0].data, dtype="f8") / np.nansum(frames[0], dtype="f8"))
            if n == 4:
                assert abs(flux - 1.) < 1.e-5
            results.append(dict(scale=scale, pixfrac=side, shifts=n, supported=int((count > 0).sum()),
                                pixels=int(weight.size), flux_ratio=flux, max_wcs_error_px=err))

    # A blank, unresampled field with known independent noise, then a point hit.
    noisy = []
    for i, sigma in enumerate([2., 2., 2., 4., 4., 4., 8., 8.]):
        image = 100. + rng.normal(0., sigma, size=(h, w))
        if i == 2:
            image[37, 45] = 10000.
        noisy.append(f"noise{i}.fits")
        add(noisy[-1], image, header)
    stack(noisy, "weighted.fits", "--align", "none", "--cosmic-rays", "--weight", "inverse-variance")
    with fits.open(work / "weighted.fits") as hdus:
        actual = float(np.nanstd(hdus[0].data))
        predicted = float((3/4 + 3/16 + 2/64) ** -.5)
        assert abs(actual / predicted - 1) < .05
        assert hdus[1].data[37, 45] == 7 and abs(hdus[0].data[37, 45] - 100.) < 4.
        assert (hdus[1].data == 8).mean() > .998

    # Different limb widths, gain, subpixel phases, noise and one impulse.
    planet = []
    widths = [3., 1., 4., .8, 1.5, 2., .6, 2.5]
    for i, width in enumerate(widths):
        radius = np.hypot(x - 45. + rng.random(), y - 46. + rng.random())
        v = 50. + rng.uniform(340., 450.) / (1. + np.exp((radius - 15.) / width))
        v += rng.normal(0., 1., (h, w))
        if i == 2:
            v[11, 12] += 30000.
        planet.append(f"planet{i}.fits")
        add(planet[-1], v, header)
    report = stack(planet, "lucky.fits", "--align", "none", "--lucky", ".5", "--weight", "sharpness")
    keep = sorted(widths[i] for i, row in enumerate(report["inputs"]) if row["retained"])
    assert keep == sorted(widths)[:4], keep
    assert all(hashlib.sha256(f.read_bytes()).digest() == digest for f, digest in files.items())
    print(json.dumps(dict(drizzle=results, weighted_noise=actual, predicted_noise=predicted,
                          selected_widths=keep, unchanged=len(files)), indent=2))


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--scratch", type=Path, required=True)
    args = parser.parse_args()
    with TemporaryDirectory(dir=args.scratch.resolve()) as folder:
        verify(Path(folder), args.binary.resolve(strict=True))
