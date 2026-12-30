#!/usr/bin/env python3
"""Offline compressed solve controls against Astropy. Requires NumPy and Astropy."""
import argparse
import gzip
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

import numpy as np
from astropy.io import fits

from science.field_lesson import generate


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def pack(path, data, codec, header=None, q=0, **keys):
    shape = (1,) * (data.ndim - 2) + (32, 64)
    image = fits.CompImageHDU(data=data.copy(), header=header, compression_type=codec,
                              tile_shape=shape, quantize_level=q)
    for k, v in keys.items():
        image.header[k] = v
    image.writeto(path)


def run(binary, target, ref, plane=1, reject=None, auto=False):
    out = target.with_name(target.name + ".solved.fits")
    report = out.with_suffix(".json")
    hashes = sha(target), sha(ref)
    cmd = [binary, "solve", target, "--reference", ref,
           "--plane", str(plane), "--threads", "2", "--offline",
           "--output", out, "--report", report, "--json"]
    if not auto:
        cmd.extend(["--part", "1"])
    p = subprocess.run(cmd, capture_output=True, text=True, timeout=150)
    assert hashes == (sha(target), sha(ref))
    if reject:
        assert p.returncode and reject in p.stderr, p.stderr
        assert not out.exists() and not report.exists()
        return
    assert p.returncode == 0, p.stderr
    result = json.loads(p.stdout)
    assert result == json.loads(report.read_text())
    assert hashes == (result["input"]["sha256"], result["reference"]["sha256"])
    assert result["input"]["plane"] == plane and result["input"]["part"] == 1
    assert result["output"]["sha256"] == sha(out)
    assert result["input"]["storage"]["exact_export"]
    assert result["quality"]["held_out"] >= 3
    return out, result


def compare(target, out, plane=1):
    with fits.open(target, do_not_scale_image_data=True) as src, \
            fits.open(out, do_not_scale_image_data=True) as dst:
        a, b = src[1], dst[0]
        assert len(dst) == 1 and b.data.ndim == 2
        for key in ("BITPIX", "BSCALE", "BZERO", "BLANK", "BUNIT", "EXPTIME", "DATE-OBS"):
            assert a.header.get(key) == b.header.get(key), key
        raw = a.data.reshape((-1,) + a.data.shape[-2:])[plane - 1]
        assert raw.shape == b.shape
        assert raw.astype(raw.dtype.newbyteorder(">")).tobytes() == b.data.tobytes()
    with fits.open(target) as src, fits.open(out) as dst:
        physical = src[1].data
        np.testing.assert_array_equal(physical.reshape((-1,) + physical.shape[-2:])[plane - 1],
                                      dst[0].data)


def controls(binary, d):
    generate(d)
    source = fits.getdata(d / "target.fits")
    # Cross a strip boundary in the output, including an incomplete tile row.
    sky = np.random.default_rng(42).normal(1000, 4.5, (245, 1024)).astype("i2")
    plane = np.vstack([source, sky])
    plane[-1, -1] = -32768
    cube = np.stack([np.zeros_like(plane), plane])
    target = d / "rice.fits.fz"
    pack(target, cube, "RICE_1", BSCALE=0.5, BZERO=101.75, BLANK=-32768, EXPTIME=60.0)
    ref = d / "ref.fits.fz"
    pack(ref, fits.getdata(d / "reference.fits"), "GZIP_2", fits.getheader(d / "reference.fits"))
    nested = d / "reference.fits.gz"
    nested.write_bytes(gzip.compress(ref.read_bytes(), mtime=0))
    out, result = run(binary, target, nested, 2)
    assert result["reference"]["storage"]["gzip"]
    assert result["reference"]["storage"]["tiles"] == "GZIP_2"
    compare(target, out, 2)
    assert np.isnan(fits.getdata(out)[-1, -1])
    summary = {"scaled_cube": result["quality"]["held_out_rms_arcsec"]}
    # A mirrored observed field checks bit patterns, including the mantissa
    # bits that would be lost if the f32 detector supplied the output pixels.
    real = Path("site/sky.fits")
    pixels = fits.getdata(real)[:, ::-1]
    signed = np.rint(pixels * 10000).astype("i2")
    for dtype, codec in (("u2", "RICE_1"), ("f4", "GZIP_2"), ("f8", "GZIP_1"), ("i8", "GZIP_1")):
        target = d / (dtype + ".fits.fz")
        if dtype.startswith("f"):
            data = pixels.astype(dtype) * (1 + 1e-10)
            data[0, 0] = -0.0
            data.view("u" + dtype[1])[0, 1] = 0x7FC00123 if dtype == "f4" else 0x7FF8000000000123
        else:
            data = (signed.astype("i8") + 500).astype(dtype)
        pack(target, data, codec)
        out, result = run(binary, target, real)
        compare(target, out)
        assert fits.getdata(out).astype(dtype).tobytes() == data.tobytes()
        summary[dtype] = result["quality"]["held_out_rms_arcsec"]
    # A constant integer ZBLANK must become a BLANK on the output image.
    # This value cannot survive a round trip through a double.
    blank = 2**53 + 1
    data = signed.astype("i8")
    data[0, 0] = blank
    target = d / "null.fits.fz"
    pack(target, data, "GZIP_1")
    with fits.open(target, mode="update", disable_image_compression=True) as hdus:
        hdus[1].header["ZBLANK"] = blank
    out, _ = run(binary, target, real)
    assert fits.getheader(out)["BLANK"] == blank
    assert fits.getdata(out, do_not_scale_image_data=True)[0, 0] == blank
    assert np.isnan(fits.getdata(out)[0, 0])
    conflict = d / "conflict.fits.fz"
    conflict.write_bytes(target.read_bytes())
    with fits.open(conflict, mode="update", disable_image_compression=True) as hdus:
        hdus[1].header["BLANK"] = 777
    run(binary, conflict, real, reject="Conflicting")
    for codec, data in (("HCOMPRESS_1", signed), ("RICE_1", pixels), ("GZIP_2", pixels)):
        target = d / (codec + ".fits.fz")
        pack(target, data, codec, q=16)
        run(binary, target, real, reject="unquantized")
    # A bad first image must never redirect automatic HDU selection to a
    # later image (which could be a mask or another detector).
    unknown = d / "unreadable.fits.fz"
    pack(unknown, signed, "RICE_1")
    with fits.open(unknown, mode="update", disable_image_compression=True) as hdus:
        hdus[1].header["ZCMPTYPE"] = "UNKNOWN"
        hdus.append(fits.ImageHDU(signed))
    run(binary, unknown, real, reject="HDU 1", auto=True)
    quantized = d / "quantized.fits.fz"
    pack(quantized, fits.getdata(real), "RICE_1", header=fits.getheader(real), q=32)
    target = d / "lossy_ref.fits.fz"
    pack(target, signed, "RICE_1")
    out, result = run(binary, target, quantized)
    compare(target, out)
    assert result["reference"]["storage"]["exact_export"] is False
    assert any("lossy" in text for text in result["limitations"])
    print(json.dumps({"held_out_rms_arcsec": summary, "lossy_reference_warning": True,
                      "rejected_science_encodings": 3, "rejected_conflicting_null": True,
                      "refused_hdu_fallback": True}, indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    with tempfile.TemporaryDirectory() as folder:
        controls(parser.parse_args().binary.resolve(), Path(folder))
