"""Exercise native framebuffer rendering and FITS processing with no network."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile


def main():
    binary = Path(sys.argv[1]).resolve(strict=True)
    site = Path(__file__).resolve().parents[1] / "site"
    scratch = Path(os.environ.get("TMPDIR", str(Path.home() / ".cache")))
    scratch.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=scratch) as root:
        work = Path(root)
        with zipfile.ZipFile(site / "examples/night.zip") as data:
            data.extractall(work)
        frames = work / "practice/night"

        def hashes():
            return [hashlib.sha256(f.read_bytes()).digest() for f in sorted(frames.glob("*.fits"))]

        def run(*args, frame=False):
            env = dict(os.environ, ASTROCRAB_CHECK_FRAMEBUFFER="1" if frame else "0")
            p = subprocess.run([binary, *args], cwd=work, timeout=60, capture_output=True, text=True, env=env)
            print(p.stderr, file=sys.stderr, flush=True)
            if p.returncode != 0:
                raise RuntimeError(f"{args} returned {p.returncode}")
            if frame:
                if "Verified native frame " not in p.stderr:
                    raise RuntimeError("no frame was verified")
            else:
                return json.loads(p.stdout)

        before = hashes()
        s = run("stack", frames, "--combine", "clipped", "-o", "stack.fits", "--json")
        if (len(before), s["finite_pixels"], s["full_support"]) != (5, 43264, 28988):
            raise RuntimeError(f"unexpected exposure counts {s}")
        d = run("restore", "stack.fits", "--method", "rl", "--fwhm", "3", "-o", "detail.fits", "--json")
        if not d["display_only"] or d["unfiltered_hdu"] != 1:
            raise RuntimeError("unlabelled filtered data")
        for filename, args in [(site / "sky.fits", ["--stretch", "zscale", "--zoom", "3.65", "--center", "128,128"]),
                               ("detail.fits", ["--part", "1", "--zoom", "3", "--stretch", "zscale"])]:
            run("view", filename, "--window", "--offline", *args, frame=True)
        if hashes() != before:
            raise RuntimeError("input changed")
        print("Verified native windows, stack, restoration and five input hashes")


if __name__ == "__main__":
    main()
