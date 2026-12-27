"""Independent crop checks on odd tiles, thin stripes and planes of a cube.

Run with a little-endian host and cargo build --release -p crabfits --example dump.
Pass the path to the resulting dump executable and an existing scratch directory.
The cases are regenerated and removed in that directory. Nothing is downloaded.
"""

import csv
import gzip
from pathlib import Path
import subprocess
import sys
import tempfile

import fitsio
import numpy as np


def cases(rng):
    size = 333, 517
    pixels = rng.integers(-32768, 32768, size, dtype=np.int16)
    noisy = rng.normal(100.0, 4.0, size).astype("<f4")
    noisy[::41, ::43] = np.nan
    i32 = rng.integers(-800_000, 850_000, size, dtype=np.int32)
    image = {"tile_dims": (79, 83)}
    yield "plain", pixels, {}
    yield "members", pixels, {}
    yield "rice", pixels, {"compress": "RICE", **image}
    yield "rice-u16", pixels.view("<u2"), {"compress": "RICE", **image}
    yield "rice-i32", i32, {"compress": "RICE", **image}
    yield "quantized", noisy, {"compress": "RICE", "qlevel": 4, "dither_seed": 5, **image}
    yield "hcompress", pixels, {"compress": "HCOMPRESS", "hcomp_scale": 0, **image}
    yield "mask", np.abs(pixels.astype("<i4")) % 11, {"compress": "PLIO", **image}
    yield "gzip1", i32, {"compress": "GZIP", **image}
    yield "gzip2-i16", pixels, {"compress": "GZIP_2", **image}
    yield "gzip2-i32", i32, {"compress": "GZIP_2", **image}
    yield "gzip2-float", noisy, {"compress": "GZIP_2", "qlevel": 0, **image}
    cube = np.stack([pixels, -pixels, pixels[::-1], pixels[:, ::-1]])
    for method in (None, "RICE", "GZIP_2"):
        options = {"compress": method, "tile_dims": (2, 79, 83)} if method else {}
        yield "cube-" + (method or "plain"), cube, options


def ranges(rng, shape):
    y, x = shape[-2:]
    for i, (row, column, h, w) in enumerate(
        [
            (0, 0, 1, 1),
            (y - 1, x - 1, 1, 1),
            (y - 31, x - 61, 31, 61),
            (0, x - 1, y, 1),
            (y - 1, 0, 1, x),
            (12, 12, 1, 91),
            (78, 82, 2, 2),
            (79, 83, 79, 83),
            (78, 82, 241, 391),
            (0, 0, y, x),
        ]
    ):
        coords = [slice(row, row + h), slice(column, column + w)]
        if len(shape) == 3:
            coords.insert(0, [slice(1, 3), slice(3, 4), slice(0, 4)][i % 3])
        yield tuple(coords)
    for _ in range(13):
        yield tuple(slice(*sorted(rng.choice(n + 1, size=2, replace=False))) for n in shape)


def check(name, data, options, folder, binary):
    part = int(bool(options))
    file = folder / f"{name}.fits"
    fitsio.write(str(file), data, **options)
    truth = fitsio.read(str(file), ext=part)
    if name != "quantized" and not np.array_equal(data, truth, equal_nan=True):
        raise ValueError(f"{name}: lossless reference did not round-trip")
    if name == "members":
        original = file.read_bytes()
        file = file.with_suffix(".fits.gz")
        file.write_bytes(
            b"".join(gzip.compress(original[i : i + 21761], mtime=0) for i in range(0, len(original), 21761))
        )
    dump = folder / "pixels"
    tested = count = changed = 0
    for slices in ranges(np.random.default_rng(20261227), truth.shape):
        request = ",".join(f"{r.start}..{r.stop}" for r in reversed(slices))
        subprocess.run([binary, file, str(part), dump, request], check=True, stdout=subprocess.DEVNULL)
        got = np.fromfile(dump, dtype="<f8")
        dump.unlink()
        expected = truth[slices].ravel()
        if got.shape != expected.shape:
            raise ValueError(f"{name}, {request}: wrong shape")
        # CFITSIO restores quantized data into the declared f32 type.
        a = got.astype(expected.dtype)
        if expected.dtype.kind == "f":
            different = (a.view("<u4") != expected.view("<u4")) & ~(np.isnan(a) & np.isnan(expected))
        else:
            different = got != expected
        changed += int(different.sum())
        tested += len(got)
        count += 1
        if changed:
            raise ValueError(f"{name}, {request}: {changed} differences")
    return [name, count, tested, changed]


def main():
    if sys.byteorder != "little":
        sys.exit("the dump example uses native byte order")
    binary = Path(sys.argv[1]).resolve(strict=True)
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["case", "crops", "values", "differences"])
    for case in cases(np.random.default_rng(506)):
        with tempfile.TemporaryDirectory(dir=sys.argv[2]) as d:
            writer.writerow(check(*case, Path(d), binary))
            sys.stdout.flush()


if __name__ == "__main__":
    main()
