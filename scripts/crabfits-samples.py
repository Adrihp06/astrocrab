#!/usr/bin/env python3
"""Writes the samples of crabfits/tests/samples with CFITSIO (fitsio) and Astropy.

NAME.fits is packed; NAME.plain.fits is what CFITSIO itself (or Astropy, for what CFITSIO cannot read)
unpacks from it. Needs numpy, fitsio and astropy.
"""
import os
import sys
import warnings

import fitsio
import numpy as np
from astropy.io import fits

warnings.simplefilter("ignore")
D = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../crabfits/tests/samples/")
os.makedirs(D, exist_ok=True)
rng = np.random.default_rng(5)
Y, X = np.indices((43, 57))
SKY = rng.normal(200, 8, Y.shape)
for _ in range(9):
    y, x = rng.integers(0, 43), rng.integers(0, 57)
    SKY += 10 ** rng.uniform(2, 4.3) * np.exp(-((Y - y) ** 2 + (X - x) ** 2) / 8)
BYTE = SKY.clip(0, 255).astype("u1")
SHORT = SKY.astype("i2")
USHORT = (SKY + 30000).clip(0, 65535).astype("u2")
LONG = (SKY * 3000 - 6e5).astype("i4")
REAL = SKY.astype("f4")
HOLES = REAL.copy()
HOLES[::5, ::7] = np.nan
HOLES[1::5, ::3] = 0
MASK = np.where(SKY > 260, 7000, np.where(X % 9 == 0, 3, 0)).astype("i2")
CUBE = rng.normal(100, 5, (4, 11, 13)).astype("f4")


def plain(name):
    path = D + name + ".fits"
    try:
        data = fitsio.read(path, ext=1)
    except Exception:
        data = fits.getdata(path, ext=1)
    fits.PrimaryHDU(data).writeto(D + name + ".plain.fits", overwrite=True)


def cfitsio(name, data, **how):
    if how.get("compress") != "HCOMPRESS" or data.dtype.kind == "f":
        how.setdefault("dither_seed", 9990)
    with fitsio.FITS(D + name + ".fits", "rw", clobber=True) as f:
        f.write(data, **how)
    plain(name)


def astropy(name, data, codec, **how):
    hdu = fits.CompImageHDU(data, compression_type=codec, **how)
    fits.HDUList([fits.PrimaryHDU(), hdu]).writeto(D + name + ".fits", overwrite=True)
    plain(name)


ONE, TWO = "SUBTRACTIVE_DITHER_1", "SUBTRACTIVE_DITHER_2"
cfitsio("rice_u8", BYTE, compress="RICE")
cfitsio("rice_i16", SHORT, compress="RICE")
cfitsio("rice_u16_tiles", USHORT, compress="RICE", tile_dims=(16, 16))
cfitsio("rice_i32", LONG, compress="RICE")
cfitsio("rice_noise", rng.integers(-(2**31), 2**31 - 1, (9, 40)).astype("i4"), compress="RICE")
cfitsio("rice_f32_dither1", REAL, compress="RICE", qmethod=ONE, qlevel=4)
cfitsio("rice_f32_dither2", HOLES, compress="RICE", qmethod=TWO, qlevel=4)
cfitsio("rice_f64_plain", HOLES.astype("f8"), compress="RICE", qmethod="NO_DITHER", qlevel=4)
cfitsio("rice_cube", CUBE, compress="RICE", tile_dims=(2, 5, 6), qmethod=ONE, qlevel=4)
cfitsio("gzip1_i16", SHORT, compress="GZIP")
cfitsio("gzip2_i32", LONG, compress="GZIP_2")
cfitsio("gzip2_f32_exact", HOLES, compress="GZIP_2", qlevel=0)
cfitsio("plio_mask", MASK, compress="PLIO")
cfitsio("hcompress_i16", SHORT, compress="HCOMPRESS")
cfitsio("hcompress_i32", LONG, compress="HCOMPRESS", tile_dims=(20, 19))
cfitsio("hcompress_f32", REAL, compress="HCOMPRESS", qmethod=ONE, qlevel=4)
for smooth in (False, True):
    how = dict(hcomp_scale=6, hcomp_smooth=smooth, tile_shape=(22, 30))
    astropy(f"hcompress_lossy_{'smooth' if smooth else 'sharp'}", SHORT, "HCOMPRESS_1", **how)
astropy("nocompress_f32", REAL, "NOCOMPRESS", quantize_level=0)

# A table with every type. The values follow from the number of the row: the test knows them.
n = 20
i = np.arange(n)
lists = np.empty(n, dtype=object)
words = np.empty(n, dtype=object)
for k in range(n):
    lists[k] = (np.arange(k % 4) + k).astype("f4")
    words[k] = (np.arange(k % 3) * 1000 - k).astype("i2")
C = fits.Column
table = fits.BinTableHDU.from_columns(
    [
        C("BYTE", "B", array=i.astype("u1")),
        C("SIGNED", "B", bzero=-128, array=(i - 10).astype("i1")),
        C("SHORT", "I", array=(i * 1000 - 9000).astype("i2"), null=-9000),
        C("USHORT", "I", bzero=32768, array=(i * 3000).astype("u2")),
        C("INT", "J", array=(i * 100_000_000 - 10**9).astype("i4")),
        C("UINT", "J", bzero=2**31, array=(i * 200_000_000).astype("u4")),
        C("LONG", "K", array=(i * 4 * 10**17 - 4 * 10**18).astype("i8")),
        C("REAL", "E", unit="mag", array=(i / 4).astype("f4")),
        C("DOUBLE", "3D", dim="(3,1)", array=np.stack([i / 8, i * 1.0, -i * 1.0], 1).reshape(n, 1, 3)),
        C("COMPLEX", "C", array=(i + 2j * i).astype("c8")),
        C("SCALED", "I", array=i.astype("i2")),
        C("NAME", "9A", array=[f"star {k}" for k in i]),
        C("GOOD", "L", array=i % 3 == 0),
        C("BITS", "11X", array=(i[:, None] >> (np.arange(11) % 5)) & 1 == 1),
        C("LIST", "PE()", array=lists),
        C("LONGLIST", "QI()", array=words),
    ],
    name="EVERYTHING",
)
table.header["TSCAL11"] = 0.5
table.header["TZERO11"] = 10.0
ascii_table = fits.TableHDU.from_columns(
    [
        C("ID", "I6", array=i * 7 - 20),
        C("MAG", "F9.3", array=i / 8),
        C("BIG", "D25.17", array=i * 1e200),
        C("NAME", "A8", array=[f"n{k}" for k in i]),
    ],
    name="TEXT",
)
fits.HDUList([fits.PrimaryHDU(), table, ascii_table]).writeto(D + "tables.fits", overwrite=True, checksum=True)

# Plain images: the values also follow from the place.
parts = [fits.PrimaryHDU()]
base = np.arange(5 * 6 * 7).reshape(5, 6, 7)
for kind in ("u1", "i1", "i2", "u2", "i4", "u4", "i8", "u8", "f4", "f8"):
    parts.append(fits.ImageHDU((base - (0 if kind[0] == "u" else 100)).astype(kind), name=kind))
scaled = fits.ImageHDU((base - 100).astype("i2"), name="scaled")
scaled.header["BLANK"] = -100
scaled.header["BSCALE"] = 0.25
scaled.header["BZERO"] = 3.0
blank = fits.ImageHDU((base - 100).astype("i2"), name="blank")
blank.header["BLANK"] = -99
fits.HDUList([*parts, scaled, blank]).writeto(D + "images.fits", overwrite=True, checksum=True)
print(sum(os.path.getsize(D + f) for f in os.listdir(D)) // 1024, "KB", file=sys.stderr)
