"""Verify the WISE times and measurements against the same four IRSA exposures.

Usage: python3 -I wise.py REF CAND FRAME_DIRECTORY
The directory is the one used by scripts/moving_real_nemesis.py. No downloads.
"""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

baseline, candidate, directory = (Path(arg).resolve() for arg in sys.argv[1:4])
observed = {
    "02659r140": "2019-02-02T16:24:21.521",
    "02663r141": "2019-02-02T19:32:51.590",
    "02667r141": "2019-02-02T22:41:21.659",
    "02671r140": "2019-02-03T01:49:40.728",
}
frames = [directory / (name + "-w2-int-1b.fits") for name in observed]


def digest():
    return [hashlib.sha256(p.read_bytes()).hexdigest() for p in frames]


def run(binary, command, *args):
    p = subprocess.run([binary, command, *args, "--json"], capture_output=True, text=True)
    if p.returncode not in (0, 2, 3, 4):
        raise RuntimeError(f"{command}: {p.stderr}")
    return json.loads(p.stdout)


def check(ok, hint):
    if not ok:
        raise ValueError(hint)


def test_times():
    for path, when in zip(frames, observed.values(), strict=True):
        before, after = [run(binary, "doctor", path) for binary in (baseline, candidate)]
        old, new = [{c["id"]: c for c in r["checks"]} for r in (before, after)]
        check(old.pop("date")["status"] == "fail", "expected the v0.6.3 date failure")
        time = new.pop("date")
        values = time["measurements"]
        check(time["status"] == "warning", time)
        check(values["sequence_utc"] == when + "+00:00", time)
        check(values["sequence_keyword"] == "MJD_OBS", time)
        check(values["used_utc"] is None, "unexpected position lookup time")
        check(old == new, f"other image checks changed for {path.name}")
        print(path.name, values["sequence_utc"], time["status"])


def test_motion():
    def measurements(binary):
        doc = run(binary, "moving", *frames, "--control-trials", "0")
        for key in ("generated", "elapsed_ms", "steps_ms"):
            del doc[key]
        for frame, expected in zip(doc["exposures"], observed.values(), strict=True):
            check(frame["time"]["utc"] == expected + "Z", frame["time"])
            del frame["time"]["how"]
        return doc

    old, new = (measurements(b) for b in (baseline, candidate))
    check(old == new, "different motion results")
    check(new["sources"]["in_tracks"] >= 4, "failed to recover a track")
    print("moving: identical measurements and associations")


def test_difference():
    old, new = [run(b, "compare", frames[1], frames[0]) for b in (baseline, candidate)]
    for doc in (old, new):
        del doc["total_ms"]
        for timing in doc["timings_ms"]:
            del timing["ms"]
        for frame in (doc["science"], doc["reference"]["image"]):
            expected = "MJD_OBS" if doc is new else "MJD_OBS or DATE_OBS"
            check(frame["date_keyword"] == expected, frame["date_keyword"])
            del frame["date_keyword"]
    check(old == new, "different comparison results")
    print("compare: identical residuals, source keyword retained")


before = digest()
with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR", str(directory.parent))) as work:
    os.environ["ASTROCRAB_DATA"] = work
    test_times()
    test_motion()
    test_difference()
check(before == digest(), "input files changed")
