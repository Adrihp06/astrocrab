"""A tiny FITS writer and an independent "truth" reader, used only by the readers study (docs/readers.md).

The truth reader is deliberately not one of the engines under test: it parses plain (uncompressed) images with numpy and
nothing else. Tile-compressed truth comes from CFITSIO's `funpack` and is then parsed here. Run with `python -I`.
"""
import gzip
import hashlib
import json
import re
import struct
import numpy as np

BLOCK = 2880
DTYPE = {8: ">u1", 16: ">i2", 32: ">i4", 64: ">i8", -32: ">f4", -64: ">f8"}


def card(key, value=None, comment=""):
    if value is None:
        text = f"{key:<8}"
    else:
        if isinstance(value, bool):
            v = "T" if value else "F"
            v = f"{v:>20}"
        elif isinstance(value, int):
            v = f"{value:>20d}"
        elif isinstance(value, float):
            v = f"{value:>20.17G}"
            if "." not in v and "E" not in v and "N" not in v:
                v = f"{value:>20.1f}"
            v = v.replace("E+", "E").replace("E-0", "E-").replace("E0", "E")
            v = f"{v.strip():>20}"
        else:
            s = str(value).replace("'", "''")
            v = f"'{s:<8}'"
            v = f"{v:<20}"
        text = f"{key:<8}= {v}"
        if comment:
            text += f" / {comment}"
    return text[:80].ljust(80).encode("ascii")


def header_bytes(cards):
    raw = b"".join(cards) + card("END")
    return raw + b" " * (-len(raw) % BLOCK)


def image_cards(bitpix, shape_xy, primary=True, bzero=None, bscale=None, blank=None, extra=(), extname=None):
    """`shape_xy` is the FITS order: NAXIS1 first."""
    c = [card("SIMPLE", True)] if primary else [card("XTENSION", "IMAGE"), ]
    c.append(card("BITPIX", bitpix))
    c.append(card("NAXIS", len(shape_xy)))
    for i, n in enumerate(shape_xy, 1):
        c.append(card(f"NAXIS{i}", n))
    if not primary:
        c += [card("PCOUNT", 0), card("GCOUNT", 1)]
    if extname:
        c.append(card("EXTNAME", extname))
    if bscale is not None:
        c.append(card("BSCALE", float(bscale)))
    if bzero is not None:
        c.append(card("BZERO", float(bzero)))
    if blank is not None:
        c.append(card("BLANK", int(blank)))
    c += list(extra)
    return c


def data_bytes(array, bitpix):
    """Stored values (already in the stored type) to big-endian bytes, padded to a block."""
    raw = np.ascontiguousarray(array).astype(DTYPE[bitpix], copy=False).tobytes()
    return raw + b"\0" * (-len(raw) % BLOCK)


def write_hdus(path, hdus):
    """hdus: list of (header_cards, data_bytes)."""
    with open(path, "wb") as f:
        for cards, data in hdus:
            f.write(header_bytes(cards))
            f.write(data)


def write_image(path, stored, bitpix, **kw):
    """One primary image. `stored` is the array of stored numbers, shape (ny, nx) or (nz, ny, nx)."""
    shape_xy = list(reversed(stored.shape))
    write_hdus(path, [(image_cards(bitpix, shape_xy, **kw), data_bytes(stored, bitpix))])


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 22), b""):
            h.update(b)
    return h.hexdigest()


# ---------------------------------------------------------------- truth reader

def _value(text):
    text = text.strip()
    if text.startswith("'"):
        m = re.match(r"'((?:[^']|'')*)'", text)
        return m.group(1).replace("''", "'").rstrip() if m else text
    text = text.split("/")[0].strip()
    if text in ("T", "F"):
        return text == "T"
    try:
        return int(text)
    except ValueError:
        try:
            return float(text.replace("D", "E"))
        except ValueError:
            return text


def parse_hdus(data):
    """Headers and data offsets of every HDU of a plain file in memory (bytes)."""
    out, at = [], 0
    while at + BLOCK <= len(data):
        header, pos, end = {}, at, False
        while not end and pos + BLOCK <= len(data):
            for i in range(36):
                c = data[pos + i * 80: pos + i * 80 + 80].decode("latin-1")
                key = c[:8].strip()
                if key == "END":
                    end = True
                    break
                if c[8:10] == "= " and key not in header:
                    header[key] = _value(c[10:])
            pos += BLOCK
        if not end:
            break
        axes = [header[f"NAXIS{i}"] for i in range(1, header.get("NAXIS", 0) + 1)]
        n = abs(header.get("BITPIX", 8)) // 8
        count = (int(np.prod(axes)) if axes else 0) + header.get("PCOUNT", 0)
        nbytes = count * header.get("GCOUNT", 1) * n if axes else 0
        out.append({"header": header, "start": pos, "bytes": nbytes, "axes": axes})
        at = pos + nbytes + (-nbytes % BLOCK)
    return out


def truth(path_or_bytes, hdu=0, plane=None):
    """Physical values as float64, shape (..., ny, nx); NaN where BLANK says there is no data. Plain images only."""
    data = path_or_bytes if isinstance(path_or_bytes, bytes) else open(path_or_bytes, "rb").read()
    if data[:2] == b"\x1f\x8b":
        data = gzip.decompress(data)
    h = parse_hdus(data)[hdu]
    hd, axes = h["header"], h["axes"]
    raw = np.frombuffer(data, dtype=DTYPE[hd["BITPIX"]], count=int(np.prod(axes)), offset=h["start"]).reshape(axes[::-1])
    phys = raw.astype(np.float64)
    if "BLANK" in hd and hd["BITPIX"] > 0:
        phys[raw == hd["BLANK"]] = np.nan
    phys = phys * hd.get("BSCALE", 1.0) + hd.get("BZERO", 0.0)
    if "BLANK" in hd and hd["BITPIX"] > 0:
        phys[raw == hd["BLANK"]] = np.nan
    if plane is not None:
        phys = phys[plane]
    return phys


def to_f32(phys):
    """The common conversion: round to nearest, overflow to infinity (what a C cast of a double does)."""
    with np.errstate(over="ignore"):
        return phys.astype(np.float32)


def dump_json(path, obj):
    with open(path, "w") as f:
        json.dump(obj, f, indent=1, sort_keys=True)
        f.write("\n")
