#!/usr/bin/env python3
"""Writes the controlled data of the readers study (docs/readers.md) and a manifest with the SHA-256 of every file.

    python -I gen_data.py DATA_DIR --fpack /path/to/fpack --funpack /path/to/funpack [--real DIR_WITH_REAL_FILES]

Everything is deterministic (fixed seeds). The files are written by this script (plain images) or by CFITSIO's `fpack`
(tile compression), and their "truth" (the physical values, float64) is computed here with numpy, or with `funpack`
for lossy compression. Nothing here uses any of the readers that are compared. Files are NOT versioned: they are
regenerated, and the manifest lets anybody check that they are the same bytes.
"""
import argparse
import gzip
import os
import subprocess
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import fitsref as F  # noqa: E402


def sky(ny, nx, seed, bias=1000.0, sigma=30.0, nstars=300, peak=20000.0, dtype=np.float32):
    """A noisy sky with a gradient and gaussian stars: compresses like a real exposure does."""
    rng = np.random.default_rng(seed)
    y = np.linspace(0, 1, ny, dtype=np.float32)[:, None]
    x = np.linspace(0, 1, nx, dtype=np.float32)[None, :]
    img = bias + 40 * np.sin(3 * x) * np.cos(2 * y) + 25 * x * y
    img = img + rng.normal(0, sigma, (ny, nx)).astype(np.float32)
    for _ in range(nstars):
        cy, cx = rng.integers(0, ny), rng.integers(0, nx)
        fw = rng.uniform(1.5, 4.0)
        a = peak * rng.uniform(0.01, 1.0) ** 2
        r = int(4 * fw) + 1
        y0, y1, x0, x1 = max(cy - r, 0), min(cy + r + 1, ny), max(cx - r, 0), min(cx + r + 1, nx)
        yy, xx = np.mgrid[y0:y1, x0:x1]
        img[y0:y1, x0:x1] += (a * np.exp(-((yy - cy) ** 2 + (xx - cx) ** 2) / (2 * fw ** 2))).astype(np.float32)
    return img.astype(dtype)


def index_image(ny, nx, dtype):
    """Every pixel different where the type allows it: orientation and flips show immediately."""
    v = np.arange(ny * nx, dtype=np.int64).reshape(ny, nx)
    return v


class Gen:
    def __init__(self, out, fpack, funpack):
        self.out, self.fpack, self.funpack = out, fpack, funpack
        self.cases = []
        os.makedirs(out, exist_ok=True)

    def path(self, name):
        return os.path.join(self.out, name)

    def add(self, name, hdu=0, truth_path=None, group="", tags="", expect="ok", note="", plane=None, shape=None,
            bitpix=None, bzero=None, bscale=None, blank=None, comp=None, truth_src=None):
        """`truth_path`: a stored float64 file; or `truth_src`: how to compute it when the check runs (large images keep
        no truth file, so the data directory stays small): {"file", "hdu", "plane", "mode": "plain" | "funpack"}."""
        p = self.path(name)
        if truth_path is None and truth_src is None and expect == "ok":
            truth_src = {"file": name, "hdu": hdu, "plane": plane, "mode": "plain"}
        self.cases.append({
            "id": name, "file": name, "sha256": F.sha256(p), "bytes": os.path.getsize(p), "hdu": hdu,
            "truth": truth_path, "truth_src": truth_src, "group": group, "tags": tags, "expect": expect, "note": note,
            "plane": plane, "shape_xy": shape, "bitpix": bitpix, "bzero": bzero, "bscale": bscale, "blank": blank,
            "compression": comp,
        })

    def save_truth(self, name, phys):
        """Small images keep their truth (float64, little endian) in a file; large ones return None."""
        if phys.size > 3_000_000:
            return None
        tp = name + ".truth.f64"
        np.ascontiguousarray(phys, dtype="<f8").tofile(self.path(tp))
        return tp

    def plain(self, name, stored, bitpix, group, tags="", note="", bzero=None, bscale=None, blank=None, extra=()):
        """Writes `stored` (ny, nx) and its truth."""
        p = self.path(name)
        F.write_image(p, stored, bitpix, bzero=bzero, bscale=bscale, blank=blank, extra=list(extra))
        tp = self.save_truth(name, F.truth(p))
        self.add(name, 0, tp, group, tags, note=note, shape=[stored.shape[-1], stored.shape[-2]], bitpix=bitpix,
                 bzero=bzero, bscale=bscale, blank=blank)
        return p

    def base(self, src):
        return next(c for c in self.cases if c["id"] == src)

    def compress(self, src, name, args, group, tags, note="", lossy=False, hdu=1):
        dst = self.path(name)
        if os.path.exists(dst):
            os.remove(dst)
        subprocess.run([self.fpack, *args, "-O", dst, self.path(src)], check=True)
        b = self.base(src)
        tp, tsrc = None, None
        if lossy:
            # lossy codec: the truth is what CFITSIO's funpack gives (the reference implementation of the standard)
            tmp = self.path(name + ".plain.tmp")
            if os.path.exists(tmp):
                os.remove(tmp)
            subprocess.run([self.funpack, "-O", tmp, dst], check=True)
            phys = F.truth(tmp)
            os.remove(tmp)
            tp = self.save_truth(name, phys)
            tsrc = {"file": name, "hdu": hdu, "plane": None, "mode": "funpack"}
            note = (note + " Truth is the decoding by CFITSIO funpack (lossy codec).").strip()
        else:
            tp, tsrc = b["truth"], b["truth_src"]
        self.add(name, hdu, tp, group, tags, note=note, shape=b["shape_xy"], bitpix=b["bitpix"], bzero=b["bzero"],
                 bscale=b["bscale"], blank=b["blank"], comp=" ".join(args), truth_src=tsrc)

    def gz(self, src, name, group, tags):
        with open(self.path(src), "rb") as f, open(self.path(name), "wb") as g:
            g.write(gzip.compress(f.read(), compresslevel=6, mtime=0))
        b = self.base(src)
        self.add(name, 0, b["truth"], group, tags, shape=b["shape_xy"], bitpix=b["bitpix"], bzero=b["bzero"],
                 bscale=b["bscale"], blank=b["blank"], comp="gzip -6 whole file", truth_src=b["truth_src"])


def speed_set(g, n):
    big = (n, n)
    rng = np.random.default_rng(1)
    i16 = np.clip(sky(*big, 11, bias=1000, sigma=30, peak=30000), -32768, 32767).astype(np.int16)
    g.plain("s_i16_plain.fits", i16, 16, "speed", "int16")
    u16s = np.clip(sky(*big, 12, bias=1000, sigma=30, peak=60000), 0, 65535).astype(np.uint16)
    g.plain("s_u16_bzero.fits", (u16s.astype(np.int32) - 32768).astype(np.int16), 16, "speed", "uint16",
            bzero=32768, bscale=1)
    sc = np.clip(sky(*big, 13, bias=1000, sigma=30, peak=30000), -32767, 32767).astype(np.int16)
    sc[100, 100] = -32768
    sc[3000, 17] = -32768
    g.plain("s_i16_bscale_blank.fits", sc, 16, "speed", "int16,BSCALE,BZERO,BLANK", bzero=250.25, bscale=1.5,
            blank=-32768)
    f32 = sky(*big, 14, bias=1000, sigma=30, peak=30000)
    f32[10, 10] = np.nan
    f32[2000, 3000] = np.nan
    g.plain("s_f32_plain.fits", f32, -32, "speed", "float32,NaN")
    i32 = (sky(n // 2, n // 2, 15, bias=100000, sigma=300, peak=3e6)).astype(np.int32)
    g.plain("s_i32_plain.fits", i32, 32, "speed", "int32")
    f64 = sky(n // 2, n // 2, 16, bias=1000, sigma=30, peak=30000, dtype=np.float64)
    g.plain("s_f64_plain.fits", f64, -64, "speed", "float64")
    g.gz("s_i16_plain.fits", "s_i16_plain.fits.gz", "speed", "gzip whole file")
    # tile compression written by CFITSIO fpack
    g.compress("s_i16_plain.fits", "s_i16_rice_rows.fits.fz", ["-r"], "speed", "tile Rice, row tiles")
    g.compress("s_i16_plain.fits", "s_i16_rice_t128.fits.fz", ["-r", "-t", "128,128"], "speed", "tile Rice, 128x128 tiles")
    g.compress("s_i16_plain.fits", "s_i16_gzip1.fits.fz", ["-g1"], "speed", "tile GZIP_1")
    g.compress("s_i16_plain.fits", "s_i16_hcompress.fits.fz", ["-h", "-s", "0", "-t", "128,128"], "speed",
               "tile HCOMPRESS lossless")
    g.compress("s_f32_plain.fits", "s_f32_rice_q4.fits.fz", ["-r", "-q7", "4"], "speed", "tile Rice, float quantised q=4 with dither", lossy=True)
    g.compress("s_f32_plain.fits", "s_f32_gzip2_lossless.fits.fz", ["-g2", "-q", "0"], "speed", "tile GZIP_2 float lossless")
    g.compress("s_u16_bzero.fits", "s_u16_rice.fits.fz", ["-r"], "speed", "tile Rice uint16")
    # several HDUs: empty primary + three images + a table; the target is HDU 2
    p = g.path("s_multi_hdu.fits")
    m = n // 2
    imgs = [np.clip(sky(m, m, 20 + i, peak=20000), -32768, 32767).astype(np.int16) for i in range(3)]
    hdus = [([F.card("SIMPLE", True), F.card("BITPIX", 8), F.card("NAXIS", 0), F.card("EXTEND", True)], b"")]
    for i, im in enumerate(imgs):
        hdus.append((F.image_cards(16, [m, m], primary=False, extname=f"IMG{i}", bzero=10.0 * i, bscale=1.0 if i != 2 else 2.0), F.data_bytes(im, 16)))
    nrow = 20000
    tab = np.zeros(nrow, dtype=[("A", ">f8"), ("B", ">i4"), ("C", ">f4")])
    tab["A"], tab["B"], tab["C"] = rng.normal(size=nrow), np.arange(nrow), rng.normal(size=nrow)
    th = [F.card("XTENSION", "BINTABLE"), F.card("BITPIX", 8), F.card("NAXIS", 2), F.card("NAXIS1", 16),
          F.card("NAXIS2", nrow), F.card("PCOUNT", 0), F.card("GCOUNT", 1), F.card("TFIELDS", 3),
          F.card("TTYPE1", "A"), F.card("TFORM1", "D"), F.card("TTYPE2", "B"), F.card("TFORM2", "J"),
          F.card("TTYPE3", "C"), F.card("TFORM3", "E"), F.card("EXTNAME", "TAB")]
    hdus.append((th, tab.tobytes() + b"\0" * (-tab.nbytes % F.BLOCK)))
    F.write_hdus(p, hdus)
    phys = imgs[2].astype(np.float64) * 2.0 + 20.0
    tp = g.save_truth("s_multi_hdu.fits", phys)
    g.add("s_multi_hdu.fits", 3, tp, "speed", "several HDUs, target is the third image (BSCALE 2, BZERO 20)", shape=[m, m],
          bitpix=16, bzero=20.0, bscale=2.0)
    # small images
    g.plain("s_i16_small256.fits", i16[:256, :256].copy(), 16, "speed", "small")
    g.plain("s_f32_small256.fits", f32[:256, :256].copy(), -32, "speed", "small")
    g.plain("s_i16_tiny64.fits", i16[:64, :64].copy(), 16, "speed", "tiny")
    # a cube, to see what each reader does with a plane
    cube = np.stack([np.clip(sky(512, 512, 40 + k, peak=20000), -32768, 32767).astype(np.int16) for k in range(8)])
    pc = g.path("s_cube_i16.fits")
    F.write_image(pc, cube, 16)
    tp = g.save_truth("s_cube_i16.fits", F.truth(pc))
    g.add("s_cube_i16.fits", 0, tp, "speed", "cube 512x512x8, plane 0 asked", plane=0, shape=[512, 512], bitpix=16,
          note="the truth file holds ALL planes (8 x 512 x 512)")


def conformance_set(g):
    ny, nx = 47, 61
    idx = index_image(ny, nx, None)

    # BITPIX 8, 16, 32, 64, -32, -64, plain
    g.plain("c_b8.fits", (idx % 251).astype(np.uint8), 8, "conf", "BITPIX 8 plain, unique pixels (orientation)")
    g.plain("c_b16.fits", (idx - 1000).astype(np.int16), 16, "conf", "BITPIX 16 plain")
    g.plain("c_b32.fits", (idx * 1000 - 1_000_000).astype(np.int32), 32, "conf", "BITPIX 32 plain")
    g.plain("c_b64.fits", (idx * 1_000_003 - 5_000_000_000).astype(np.int64), 64, "conf", "BITPIX 64 plain")
    g.plain("c_bm32.fits", (idx * 0.37 - 100).astype(np.float32), -32, "conf", "BITPIX -32 plain")
    g.plain("c_bm64.fits", (idx * 0.37 - 100).astype(np.float64), -64, "conf", "BITPIX -64 plain")
    # extremes, zeros, signs
    ext16 = np.zeros((ny, nx), np.int16)
    ext16[0, 0], ext16[0, -1], ext16[-1, 0], ext16[-1, -1] = -32768, 32767, 32767, -32768
    ext16[5, 7], ext16[6, 7] = 1, -1
    g.plain("c_b16_extremes.fits", ext16, 16, "conf", "int16 min, max, zero, sign at corners")
    # scaling
    g.plain("c_b16_bscale.fits", (idx - 1000).astype(np.int16), 16, "conf", "BSCALE and BZERO non-trivial", bscale=0.1, bzero=-3.5)
    g.plain("c_b32_bscale.fits", (idx * 1000).astype(np.int32), 32, "conf", "int32 with BSCALE, BZERO (result needs double)", bscale=2.5e-3, bzero=1.0e5)
    g.plain("c_b8_bscale.fits", (idx % 251).astype(np.uint8), 8, "conf", "uint8 with scale", bscale=0.5, bzero=10.0)
    g.plain("c_b16_bzero_only.fits", (idx - 1000).astype(np.int16), 16, "conf", "BZERO only (integer shift)", bzero=1000.0)
    g.plain("c_bm32_bscale.fits", (idx * 0.37 - 100).astype(np.float32), -32, "conf", "float32 with BSCALE, BZERO", bscale=3.0, bzero=7.0)
    # unsigned and signed-byte conventions
    g.plain("c_i8_bzero.fits", (idx % 256).astype(np.uint8), 8, "conf", "signed byte: BITPIX 8 with BZERO=-128", bzero=-128.0, bscale=1.0)
    uu = (idx * 17 % 65536).astype(np.int64)
    g.plain("c_u16.fits", (uu - 32768).astype(np.int16), 16, "conf", "uint16: BZERO 32768", bzero=32768.0, bscale=1.0)
    u32 = (idx * 1_000_003 % 4_294_967_296).astype(np.int64)
    g.plain("c_u32.fits", (u32 - 2_147_483_648).astype(np.int32), 32, "conf", "uint32: BZERO 2^31 (values above 2^24 do not fit f32)", bzero=2147483648.0, bscale=1.0)
    u64 = ((idx.astype(np.uint64) * np.uint64(7_000_000_000_000_001)) % np.uint64(2 ** 63)).astype(np.int64)
    g.plain("c_u64.fits", u64, 64, "conf", "uint64: BZERO 2^63 (values above 2^53 do not fit f64)", bzero=9223372036854775808.0, bscale=1.0)
    # BLANK
    b16 = (idx - 1000).astype(np.int16)
    b16[3, 4], b16[10, 60], b16[46, 0] = -32768, -32768, -32768
    g.plain("c_b16_blank.fits", b16, 16, "conf", "BLANK on int16, no scaling", blank=-32768)
    g.plain("c_b16_blank_bscale.fits", b16, 16, "conf", "BLANK on int16 with BSCALE, BZERO", blank=-32768, bscale=0.5, bzero=100.0)
    b32 = (idx * 1000).astype(np.int32)
    b32[0, 0], b32[20, 30] = 123456, 123456
    g.plain("c_b32_blank.fits", b32, 32, "conf", "BLANK on int32", blank=123456)
    b8 = (idx % 251).astype(np.uint8)
    b8[1, 1] = 255
    g.plain("c_b8_blank.fits", b8, 8, "conf", "BLANK on uint8", blank=255)
    g.plain("c_u16_blank.fits", np.where(idx % 97 == 0, -32768, uu - 32768).astype(np.int16), 16, "conf",
            "BLANK on uint16 (stored -32768 means blank)", blank=-32768, bzero=32768.0, bscale=1.0)
    # NaN, inf, signed zero, denormals, values not exact in f32
    nf = (idx * 0.37 - 100).astype(np.float32)
    nf[2, 3], nf[8, 8], nf[30, 50], nf[0, 0], nf[1, 1] = np.nan, np.inf, -np.inf, -0.0, 0.0
    g.plain("c_bm32_nan_inf.fits", nf, -32, "conf", "float32 with NaN, +-inf, -0.0")
    pf = np.empty((ny, nx), np.float64)
    pf[:] = 1.0 / 3.0 + idx * 1e-10
    pf[0, 1], pf[0, 2], pf[0, 3], pf[0, 4], pf[0, 5] = 1e39, -1e39, 1e-45, 5e-324, 16777217.0
    pf[1, 0], pf[2, 0], pf[3, 0] = 9007199254740993.0, np.nan, -0.0
    g.plain("c_bm64_inexact.fits", pf, -64, "conf", "doubles that do not fit f32: 1/3, 1e39 (overflow), 1e-45 (denormal in f32), 2^24+1")
    i32x = (16777216 + idx).astype(np.int32)
    g.plain("c_b32_inexact.fits", i32x, 32, "conf", "int32 above 2^24: not exact in f32")
    big = (9007199254740992 + idx * 3).astype(np.int64)
    g.plain("c_b64_inexact.fits", big, 64, "conf", "int64 above 2^53: not exact in f64 either")
    # shapes
    for nm, (a, b) in {"1x1": (1, 1), "1x500": (500, 1), "500x1": (1, 500), "asym257x3": (3, 257)}.items():
        v = (index_image(a, b, None) - 100).astype(np.int16)
        g.plain(f"c_shape_{nm}.fits", v, 16, "conf", f"shape {nm} (ny={a}, nx={b})")
    # cube with a distinct value in each plane
    cube = np.stack([(idx + 100 * k).astype(np.int16) for k in range(5)])
    pc = g.path("c_cube.fits")
    F.write_image(pc, cube, 16)
    g.add("c_cube.fits", 0, g.save_truth("c_cube.fits", F.truth(pc)), "conf", "cube 61x47x5, plane 3 asked", plane=3,
          shape=[nx, ny], bitpix=16, note="the truth file holds ALL planes")
    # multiple HDUs: no-data primary, then image HDUs; the table in the middle must be skipped by index
    hd = [([F.card("SIMPLE", True), F.card("BITPIX", 16), F.card("NAXIS", 0), F.card("EXTEND", True)], b"")]
    a = (idx - 5).astype(np.int16)
    b = (idx * 2).astype(np.int16)
    hd.append((F.image_cards(16, [nx, ny], primary=False, extname="A"), F.data_bytes(a, 16)))
    hd.append(([F.card("XTENSION", "BINTABLE"), F.card("BITPIX", 8), F.card("NAXIS", 2), F.card("NAXIS1", 8),
                F.card("NAXIS2", 2), F.card("PCOUNT", 0), F.card("GCOUNT", 1), F.card("TFIELDS", 1),
                F.card("TTYPE1", "X"), F.card("TFORM1", "D")], np.array([1.5, -2.5], ">f8").tobytes() + b"\0" * (F.BLOCK - 16)))
    hd.append((F.image_cards(16, [nx, ny], primary=False, extname="B", bscale=2.0, bzero=3.0), F.data_bytes(b, 16)))
    F.write_hdus(g.path("c_multi_hdu.fits"), hd)
    g.add("c_multi_hdu.fits", 3, g.save_truth("c_multi_hdu.fits", b.astype(np.float64) * 2 + 3), "conf",
          "empty primary, image, table, image(BSCALE 2,BZERO 3); HDU 3 asked", shape=[nx, ny], bitpix=16, bscale=2.0, bzero=3.0)
    # an HDU without data: asking for pixels there must not give an image
    F.write_hdus(g.path("c_nodata.fits"), [([F.card("SIMPLE", True), F.card("BITPIX", 16), F.card("NAXIS", 0), F.card("EXTEND", True)], b"")])
    g.add("c_nodata.fits", 0, None, "conf", "primary HDU with no data", expect="no_pixels", shape=[0, 0], bitpix=16)
    # gzip of a whole file
    g.gz("c_b16_bscale.fits", "c_b16_bscale.fits.gz", "conf", "whole file gzip with BSCALE/BZERO")
    # tile compression of the same pixels (CFITSIO as writer)
    g.compress("c_b16_blank_bscale.fits", "c_z_rice_i16_blank.fits.fz", ["-r", "-t", "61,8"], "conf", "Rice i16 with BLANK + scale")
    g.compress("c_b16.fits", "c_z_rice_i16.fits.fz", ["-r", "-t", "16,16"], "conf", "Rice i16")
    g.compress("c_b32.fits", "c_z_rice_i32.fits.fz", ["-r", "-t", "20,10"], "conf", "Rice i32")
    g.compress("c_b8.fits", "c_z_rice_u8.fits.fz", ["-r"], "conf", "Rice uint8")
    g.compress("c_u16.fits", "c_z_rice_u16.fits.fz", ["-r", "-t", "16,16"], "conf", "Rice uint16 (BZERO 32768)")
    g.compress("c_b16.fits", "c_z_gzip1_i16.fits.fz", ["-g1", "-t", "16,16"], "conf", "GZIP_1 i16")
    g.compress("c_b32.fits", "c_z_gzip2_i32.fits.fz", ["-g2", "-t", "16,16"], "conf", "GZIP_2 i32")
    g.compress("c_bm32_nan_inf.fits", "c_z_gzip2_f32_nan.fits.fz", ["-g2", "-q", "0"], "conf", "GZIP_2 float lossless with NaN, inf")
    g.compress("c_bm64.fits", "c_z_gzip2_f64.fits.fz", ["-g2", "-q", "0"], "conf", "GZIP_2 double lossless")
    g.compress("c_b16.fits", "c_z_hcompress_i16.fits.fz", ["-h", "-s", "0", "-t", "16,16"], "conf", "HCOMPRESS i16 lossless")
    g.compress("c_bm32.fits", "c_z_rice_f32_q4.fits.fz", ["-r", "-q7", "4", "-t", "61,4"], "conf", "Rice float quantised with dither", lossy=True)
    g.compress("c_bm32_nan_inf.fits", "c_z_rice_f32_nan.fits.fz", ["-r", "-q7", "8"], "conf", "Rice float quantised, NaN pixels", lossy=True)
    mask = np.where((idx % 7) < 3, idx % 300, 0).astype(np.int32)
    g.plain("c_mask_i32.fits", mask, 32, "conf", "integer mask for PLIO")
    g.compress("c_mask_i32.fits", "c_z_plio_i32.fits.fz", ["-p", "-t", "61,47"], "conf", "PLIO mask")
    # damaged files: they must be rejected or warned about, never read as if they were whole
    for name, src, frac, note in [("c_trunc_data.fits", "c_b16.fits", 0.5, "data cut in the middle"),
                                  ("c_trunc_header.fits", "c_b16.fits", 0.0, "file cut inside the header"),
                                  ("c_trunc_fz.fits.fz", "c_z_rice_i16.fits.fz", 0.6, "compressed file cut in the middle"),
                                  ("c_trunc_gz.fits.gz", "c_b16_bscale.fits.gz", 0.5, "gzip cut in the middle")]:
        raw = open(g.path(src), "rb").read()
        cut = 1000 if frac == 0.0 else int(len(raw) * frac)
        open(g.path(name), "wb").write(raw[:cut])
        base = next(c for c in g.cases if c["id"] == src)
        g.add(name, base["hdu"], base["truth"], "conf", "truncated: " + note, expect="reject", shape=base["shape_xy"],
              bitpix=base["bitpix"], note="expected: error or a clear warning; reading the missing part as zeros is a failure")


def real_set(g, real, nasa_dir):
    """Real files, copied (never modified) from folders given by the user: `SRC=name` pairs and a folder of the NASA samples."""
    import shutil
    for pair in real or []:
        src, name = pair.split("=")
        shutil.copyfile(src, g.path(name))
        phys = F.truth(g.path(name))
        g.add(name, 0, g.save_truth(name, phys), "real", "real file: " + name, shape=[phys.shape[-1], phys.shape[-2]], bitpix=-32)
    if nasa_dir:
        for fn in sorted(os.listdir(nasa_dir)):
            if not fn.endswith(".fits"):
                continue
            name = "n_" + fn
            shutil.copyfile(os.path.join(nasa_dir, fn), g.path(name))
            data = open(g.path(name), "rb").read()
            for i, h in enumerate(F.parse_hdus(data)):
                hd = h["header"]
                note = "NASA FITS sample HDU %d: %s" % (i, hd.get("XTENSION", "PRIMARY"))
                if h["axes"] and len(h["axes"]) >= 2 and not hd.get("GROUPS") and hd.get("XTENSION", "IMAGE") == "IMAGE" and 0 not in h["axes"]:
                    phys = F.truth(data, i)
                    plane = 0 if len(h["axes"]) > 2 else None
                    cid = "%s#%d" % (name, i)
                    tp = g.save_truth(cid.replace("#", "_hdu"), phys)
                    g.add(name, i, tp, "nasa", note, plane=plane, shape=h["axes"][:2], bitpix=hd["BITPIX"],
                          bzero=hd.get("BZERO"), bscale=hd.get("BSCALE"), blank=hd.get("BLANK"))
                    g.cases[-1]["id"] = cid
                else:
                    g.cases.append({"id": "%s#%d" % (name, i), "file": name, "hdu": i, "group": "nasa-other", "tags": note,
                                    "expect": "info", "truth": None, "sha256": F.sha256(g.path(name)), "bytes": len(data),
                                    "note": "not an ordinary image: table, random groups or no data", "shape_xy": None})


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--fpack", required=True)
    ap.add_argument("--funpack", required=True)
    ap.add_argument("--size", type=int, default=4096, help="side of the large images")
    ap.add_argument("--real", nargs="*", help="SRC=name real files to copy (read-only use)")
    ap.add_argument("--nasa", help="folder with the eleven NASA FITS samples (copied, never modified)")
    ap.add_argument("--skip-speed", action="store_true")
    a = ap.parse_args()
    g = Gen(a.out, a.fpack, a.funpack)
    if not a.skip_speed:
        speed_set(g, a.size)
    conformance_set(g)
    if a.real or a.nasa:
        real_set(g, a.real, a.nasa)
    F.dump_json(os.path.join(a.out, "manifest.json"), {"cases": g.cases, "numpy": np.__version__})
    print(len(g.cases), "cases in", a.out)


if __name__ == "__main__":
    main()
