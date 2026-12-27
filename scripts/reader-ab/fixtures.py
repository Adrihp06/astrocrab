"""Generate FITS input variants from the same fields as scripts/readers/gen_data.py.
Usage: python -I fixtures.py NEW_DIR [other.fits ...]
Use the NumPy / CFITSIO (fitsio) versions recorded with the results.
The .fz headers written by CFITSIO may include a time stamp. Compare the
arrays and keep the manifest from each run.
"""

from pathlib import Path
import gzip
import shutil
import sys
import hashlib

import fitsio
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "readers"))
import fitsref as F
from gen_data import sky

dest = Path(sys.argv[1])
dest.mkdir(parents=True)


def write(name, a, bp, **kw):
    path = dest / (name + ".fits")
    F.write_image(path, a, bp, **kw)
    return path


def compress(path):
    out = path.with_suffix(".fits.gz")
    with (
        path.open("rb") as f,
        out.open("wb") as g,
        gzip.GzipFile(filename="", mode="wb", fileobj=g, mtime=0, compresslevel=6) as z,
    ):
        shutil.copyfileobj(f, z)


def tiles(name, a, codec, **kw):
    path = dest / (name + ".fits.fz")
    fitsio.write(str(path), a, compress=codec, **kw)
    v = fitsio.read(str(path))
    if not np.array_equal(a, v, equal_nan=True):
        raise ValueError(f"{name} did not round-trip")


def run():
    shape = (4096, 4096)
    i16 = np.clip(sky(*shape, 11, bias=1000, sigma=30, peak=30000), -32768, 32767).astype(np.int16)
    file = write("s_i16_plain", i16, 16)
    compress(file)
    tiles("s_i16_rice_rows", i16, "RICE")
    tiles("s_i16_rice_t128", i16, "RICE", tile_dims=(128, 128))
    tiles("s_i16_gzip1", i16, "GZIP")
    tiles("s_i16_hcompress", i16, "HCOMPRESS", tile_dims=(128, 128), hcomp_scale=0)
    del i16
    f32 = sky(*shape, 14, bias=1000, sigma=30, peak=30000)
    f32[10, 10] = f32[2000, 3000] = np.nan
    write("s_f32_plain", f32, -32)
    tiles("s_f32_gzip2_lossless", f32, "GZIP_2", qlevel=0)
    q = dest / "s_f32_rice_q4.fits.fz"
    fitsio.write(str(q), f32, compress="RICE", qlevel=4, dither_seed=7)
    del f32
    u16 = np.clip(sky(*shape, 12, bias=1000, sigma=30, peak=60000), 0, 65535).astype(np.uint16)
    write("s_u16_bzero", (u16.astype("i4") - 32768).astype("i2"), 16, bzero=32768, bscale=1)
    tiles("s_u16_rice", u16, "RICE")
    del u16
    s = np.clip(sky(*shape, 13, bias=1000, sigma=30, peak=30000), -32767, 32767).astype(np.int16)
    s[100, 100] = s[3000, 17] = -32768
    write("s_i16_bscale_blank", s, 16, bzero=250.25, bscale=1.5, blank=-32768)
    del s
    for extra in sys.argv[2:]:
        p = Path(extra)
        if (dest / p.name).exists() or p.suffix != ".fits":
            sys.exit(f"expected a distinct .fits input, got {p}")
        shutil.copyfile(p, dest / p.name)
        compress(dest / p.name)
    for p in sorted(dest.glob("*.fits*")):
        with p.open("rb") as stream:
            print(hashlib.file_digest(stream, "sha256").hexdigest(), p.name)


run()
