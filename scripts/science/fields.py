"""Pinned pilot images and separate test exposures. No implicit downloads."""

import argparse
import bz2
import hashlib
import json
import os
import subprocess
from pathlib import Path
from urllib.request import Request, urlopen

import numpy as np
from astropy.io import fits

SDSS = "https://data.sdss.org/sas/dr17/eboss/photoObj/frames/301/756/2/frame-r-000756-2-"
ZTF = "https://irsa.ipac.caltech.edu/ibe/data/ztf/products/sci/"
WISE = "https://irsa.ipac.caltech.edu/ibe/data/wise/merge/merge_p1bm_frm/9r/02659r/"
FIELDS = {
    "pilot": {
        "sdss": [SDSS + "0427.fits.bz2"],
        "ztf": [ZTF + "2021/0207/370637/ztf_20210207370637_000421_zr_c16_o_q4_sciimg.fits"],
        "wise": [WISE + "140/02659r140-w2-int-1b.fits"],
    },
    "test": {
        "sdss": [SDSS + f"{n:04}.fits.bz2" for n in (440, 450, 470)],
        "ztf": [
            ZTF + s
            for s in (
                "2018/0325/251921/ztf_20180325251921_000314_zg_c08_o_q2_sciimg.fits",
                "2018/0411/467847/ztf_20180411467847_000535_zr_c11_o_q3_sciimg.fits",
            )
        ],
        "wise": [WISE + f"{n:03}/02659r{n:03}-w2-int-1b.fits" for n in (121, 160, 170)],
    },
}
PILOT_SHA = {
    "sdss": "828188a5a98076aff63bd34263b10ffedd43ff3c679144e9437645655de959fb",
    "ztf": "4741b26aa0cc8bab1ecc90a2bef77bffc35cf9cb4755183c234cc2df25588722",
    "wise": "a21cc4408ee89d63d3d8b41cdb4159fc9485e1743da7507ae004e18d729b2d5d",
}
# Angular sizes are nominal, sufficient for an injection scale.
SCALE = {"sdss": 0.396, "ztf": 1.01, "wise": 2.75}
SIZE = 896


def checksum(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def source(root, dataset, instrument, fetch):
    """Use the first available archive file. Quality never selects a field."""
    urls = FIELDS[dataset][instrument]
    path = root / dataset / (instrument + ".fits")
    path.parent.mkdir(parents=True, exist_ok=True)
    metadata = path.with_suffix(".json")
    if path.exists() and metadata.exists():
        info = json.loads(metadata.read_text())
        if checksum(path) != info["fits_sha256"] or info["url"] not in urls:
            raise ValueError(f"{path} differs from its manifest")
        return info
    if not fetch:
        raise FileNotFoundError(f"Run fields.py {dataset} --fetch --root {root} first")
    failed = []
    for url in urls:
        request = Request(
            url,
            headers={
                "User-Agent": "Astrocrab-science-validation/0.7 (https://github.com/Adrihp06/astrocrab)"
            },
        )
        try:
            with urlopen(request, timeout=90) as response:
                raw = response.read(64 * 1024**2 + 1)
        except OSError as exc:
            failed.append(f"{url}: {exc}")
            continue
        if len(raw) > 64 * 1024**2:
            raise ValueError("archive file exceeds the download budget")
        digest = hashlib.sha256(raw).hexdigest()
        if dataset == "pilot" and digest != PILOT_SHA[instrument]:
            raise ValueError("pilot archive digest changed")
        raw = bz2.decompress(raw) if url.endswith(".bz2") else raw
        if not raw.startswith(b"SIMPLE  ="):
            raise ValueError("expected an archive FITS image")
        with path.open("xb") as f:
            f.write(raw)
        info = {"url": url, "sha256": digest, "fits_sha256": checksum(path), "unavailable": failed}
        metadata.write_text(json.dumps(info, indent=2) + "\n")
        return info
    raise RuntimeError(f"No archive input available: {failed}")


def field(root, dataset, instrument, purpose):
    """Use disjoint random streams for each task and survey."""
    info = source(root, dataset, instrument, False)
    seed = hashlib.sha256((info["fits_sha256"] + ":" + purpose).encode("ascii")).digest()
    rng = np.random.default_rng(int.from_bytes(seed[:8], "big"))
    image = fits.getdata(root / dataset / (instrument + ".fits"), 0)
    y, x = np.asarray(image.shape) // 2
    r = SIZE // 2
    data = np.array(image[y - r : y + r, x - r : x + r], dtype=np.float32)
    assert data.shape == (SIZE, SIZE)
    return data, rng, info


def header(n, scale, k=0, dx=0.0, dy=0.0, name="test"):
    """Deliberately synthetic WCS, date, band, units and instrument label."""
    return fits.Header(
        {
            "OBJECT": "Synthetic sky with archive noise",
            "INSTRUME": name,
            "FILTER": "test",
            "BUNIT": "relative",
            "EXPTIME": 30.0,
            "TIMESYS": "UTC",
            "DATE-OBS": f"2025-01-03T02:{k:02}:00",
            "CTYPE1": "RA---TAN",
            "CTYPE2": "DEC--TAN",
            "CRVAL1": 359.9999,
            "CRVAL2": 18.0,
            "CRPIX1": n / 2 + 1 + dx,
            "CRPIX2": n / 2 + 1 + dy,
            "CDELT1": -scale / 3600.0,
            "CDELT2": scale / 3600.0,
        }
    )


def location_scale(x):
    centre = float(np.nanmedian(x))
    sigma = 1.4826022185 * float(np.nanmedian(abs(x - centre)))
    if not np.isfinite(sigma) or sigma <= 0.0:
        raise ValueError("unusable local noise scale")
    return centre, sigma


def command(cli, cwd, *args, accept=(0, 2)):
    cmd = [str(cli), *map(str, args), "--json", "--threads", "1"]
    run = subprocess.run(
        cmd, check=False, capture_output=True, cwd=cwd, env=dict(os.environ, ASTROCRAB_DATA=str(cwd))
    )
    if run.returncode not in accept:
        raise RuntimeError((cmd, run.returncode, run.stderr[:400], run.stdout[:260]))
    return json.loads(run.stdout)


def parser(description):
    p = argparse.ArgumentParser(description=description)
    p.add_argument("dataset", choices=list(FIELDS))
    p.add_argument("--root", type=Path, required=True, help="directory for FITS files and scratch work")
    p.add_argument("--survey", choices=list(SCALE), nargs="+", default=list(SCALE))
    return p


if __name__ == "__main__":
    p = parser(__doc__)
    p.add_argument("--fetch", action="store_true", help="download to the local scratch directory")
    args = p.parse_args()
    for name in args.survey:
        print(name, source(args.root, args.dataset, name, args.fetch), flush=True)
