"""Python readers of the study: astropy (memmap and not) and fitsio (esheldon, a wrapper of CFITSIO).

    python -I py_runner.py ENGINE FILE HDU OP DTYPE REPS WARMUP THREADS [PLANE|-] [DUMP]

ENGINE: astropy | astropy-nomemmap | fitsio.   Same protocol and JSON line as the other runners.
Each repetition opens the file, takes the HDU, reads the pixels and forces the common conversion to a new float32 (or
float64) array with numpy: so nothing stays a lazy memmap. The imports are done before the clock starts (in-process
timing); the cost of starting Python is measured by the driver in the "process" tables.
"""
import json
import os
import sys
import time

import numpy as np


# READERS_CONV=asarray (default, idiomatic: np.asarray(x, dtype, order="C"), copies only if the dtype/byte order
# needs it) or "copy" (np.array(..., copy=True), the first version of this harness, kept to quantify its effect).
CONV = os.environ.get("READERS_CONV", "asarray")


def conv(x, dt):
    if CONV == "copy":
        return np.array(x, dtype=dt)
    return np.asarray(x, dtype=dt, order="C")


def digest(pix):
    """Count NaN and sum finite values in float64 in 1M-element chunks: no whole-array temporaries (the first version
    built a bool mask, a filtered copy and a float64 copy of the whole array, 192 MiB for 16 Mpix, inside the peak)."""
    flat = pix.reshape(-1)
    nan, tot = 0, 0.0
    for i in range(0, flat.size, 1 << 20):
        c = flat[i:i + (1 << 20)].astype(np.float64)
        m = np.isnan(c)
        nan += int(m.sum())
        tot += float(np.where(np.isfinite(c), c, 0.0).sum())
    return nan, tot


def crop(nx, ny):
    w, h = min(256, nx), min(256, ny)
    return (nx - w) // 2, (ny - h) // 2, w, h


def astropy_once(engine, a):
    from astropy.io import fits
    mm = engine == "astropy"
    with fits.open(a["file"], memmap=mm) as hl:
        hdu = hl[a["hdu"]]
        if not hasattr(hdu, "shape") or hdu.header.get("NAXIS", 0) == 0 and not hdu.header.get("ZIMAGE"):
            raise ValueError("not an image HDU or no pixels")
        shape = hdu.shape
        nx = shape[-1]
        ny = shape[-2] if len(shape) > 1 else 1
        bitpix = int(hdu.header.get("ZBITPIX", hdu.header.get("BITPIX", 0)))
        if a["op"] == "header":
            return nx, ny, bitpix, None, True
        dt = np.float64 if a["is64"] else np.float32
        plane = a["plane"] if a["plane"] is not None else 0
        if a["op"] == "center":
            x0, y0, w, h = crop(nx, ny)
            idx = (plane,) if len(shape) > 2 else ()
            part = hdu.section[idx + (slice(y0, y0 + h), slice(x0, x0 + w))]
            return nx, ny, bitpix, conv(part, dt), True
        data = hdu.data
        if len(shape) > 2:
            data = data[plane]
        return nx, ny, bitpix, conv(data, dt), True


def fitsio_once(a):
    import fitsio
    with fitsio.FITS(a["file"]) as f:
        hdu = f[a["hdu"]]
        info = hdu.get_info()
        if info["hdutype"] != 0:
            raise ValueError("not an image HDU")
        dims = info["dims"]
        if not dims:
            raise ValueError("no pixels")
        nx = dims[-1]
        ny = dims[-2] if len(dims) > 1 else 1
        bitpix = int(info.get("img_equiv_type", 0))
        if a["op"] == "header":
            return nx, ny, bitpix, None, True
        dt = np.float64 if a["is64"] else np.float32
        plane = a["plane"] if a["plane"] is not None else 0
        if a["op"] == "center":
            x0, y0, w, h = crop(nx, ny)
            sl = (plane,) if len(dims) > 2 else ()
            part = hdu[sl + (slice(y0, y0 + h), slice(x0, x0 + w))]
            return nx, ny, bitpix, conv(part, dt), True
        data = hdu.read() if len(dims) <= 2 else hdu[plane, 0:ny, 0:nx]
        return nx, ny, bitpix, conv(data, dt), True


def main():
    v = sys.argv
    if len(v) < 9:
        sys.exit("usage: py_runner.py ENGINE FILE HDU OP DTYPE REPS WARMUP THREADS [PLANE|-] [DUMP]")
    engine = v[1]
    a = {"file": v[2], "hdu": int(v[3]), "op": v[4], "is64": v[5] == "f64", "reps": int(v[6]), "warmup": int(v[7]),
         "plane": int(v[9]) if len(v) > 9 and v[9] != "-" else None}
    dump = v[10] if len(v) > 10 else None
    import astropy
    import fitsio
    versions = {"astropy": "astropy %s numpy %s" % (astropy.__version__, np.__version__),
                "astropy-nomemmap": "astropy %s numpy %s" % (astropy.__version__, np.__version__),
                "fitsio": "fitsio %s (CFITSIO %s)" % (fitsio.__version__, fitsio.cfitsio_version())}
    fn = fitsio_once if engine == "fitsio" else (lambda x: astropy_once(engine, x))
    times, last, err = [], None, None
    drop_previous = os.environ.get("READERS_DROP") == "1"  # release the previous result before the next read starts
    for i in range(a["warmup"] + a["reps"]):
        if drop_previous:
            last = None
        t = time.perf_counter_ns()
        try:
            last = fn(a)
        except Exception as e:  # reported, not hidden
            err = "%s: %s" % (type(e).__name__, e)
            break
        dt = time.perf_counter_ns() - t
        if i >= a["warmup"]:
            times.append(dt)
    out = {"engine": engine, "version": versions[engine], "op": a["op"], "times_ns": times}
    if err:
        out.update(status="error", msg=err.replace("\n", " ")[:400], times_ns=[])
    else:
        nx, ny, bitpix, pix, native = last
        out.update(status="ok", nx=int(nx), ny=int(ny), bitpix=bitpix, native_region=native)
        if pix is not None:
            nan, tot = digest(pix)
            out.update(n=int(pix.size), nan=nan, sum=tot)
            if dump:
                np.ascontiguousarray(pix).astype(pix.dtype.newbyteorder("<")).tofile(dump)
        else:
            out.update(n=0, nan=0, sum=0.0)
    print(json.dumps(out))


if __name__ == "__main__":
    main()
