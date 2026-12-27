#!/usr/bin/env python3
"""Compare the native fit, zoom, inversion and selection with the released viewer.

Use a 1600x1000 Xvfb without a window manager. Each input must be a square
plain FITS with a unique basename. See README.md for the two reference fields.
"""

import argparse
import importlib.util
import json
from pathlib import Path
import struct
import subprocess
import time

spec = importlib.util.spec_from_file_location("window", Path(__file__).with_name("window.py"))
window = importlib.util.module_from_spec(spec)
spec.loader.exec_module(window)


def display(wid):
    pixels = subprocess.check_output(["xwd", "-silent", "-screen", "-id", str(wid)], timeout=4)
    h = struct.unpack_from(">25I", pixels)
    start, w, height, size = h[0] + h[19] * 12, h[4], h[5], h[12]
    window.check((w, height, h[11]) == (1280, 800, 32), "unexpected X11 window")
    # Leave out the frame, status, controls and inspector. The cursor is outside.
    return b"".join(pixels[start + y * size + 8 * 4 : start + y * size + 852 * 4] for y in range(90, 762))


def trial(root, binary, field, side):
    root.mkdir()
    with window.viewer(root, binary, field, "view", "--offline") as (proc, log):
        wid = window.wait_for(lambda: window.window_of(proc), "no viewer", 20)
        window.wait_for(lambda: "the window is ready" in log.read_text(), "no field", 20)
        time.sleep(0.45)

        def action(*args):
            subprocess.run(["xdotool", *map(str, args)], check=True, timeout=4)
            time.sleep(0.15)

        def key(name):
            action("key", "--delay", "120" if "+" in name else "20", name)

        selections = []

        def select(x, y, zoom):
            action("mousemove", "--window", wid, x, y)
            action("click", "1")
            old = set(root.glob("*.selection*.json"))
            key("ctrl+e")
            saved = window.wait_for(lambda: set(root.glob("*.selection*.json")) - old, "no export")
            (path,) = saved
            row = json.loads(path.read_text())
            selections.append({k: row[k] for k in ("clicked", "target_pixel", "mark", "sky", "sha256")})
            clicked = row["clicked"]
            ex = (side + 1) / 2 + (x - 430) / zoom
            ey = (side + 1) / 2 - (y - 426) / zoom
            window.check(
                max(abs(ex - clicked["x"]), abs(ey - clicked["y"])) < 0.01,
                f"click at {x},{y} gave {clicked}, expected {ex},{ey}",
            )
            key("Escape")

        action("windowfocus", wid)
        fit = 0.98 * 688 / side
        for x, y in [(98, 94), (761, 757), (430, 426)]:
            select(x, y, fit)
        key("1")
        action("mousemove", "--window", wid, 902, 450)

        # A renderer can clear its previous texture before uploading the next.
        # Wait for the image, never accept a blank draw as the inversion.
        def filled(previous=None):
            image = display(wid)
            if image != previous and len(set(image[:: 4 * 157])) >= 12:
                return image
            return None

        normal = window.wait_for(filled, "missing 1:1 field")
        key("i")
        inverted = window.wait_for(lambda: filled(normal), "inversion was not drawn")
        key("i")
        window.wait_for(lambda: display(wid) == normal, "inversion did not round-trip")
        select(743, 692, 1)
        key("f")
        select(761, 757, fit)
        window.check(selections[-1] == selections[1], "the fit did not return to its original position")
        window.close_window(wid)
        window.check(proc.wait(5) == 0, "could not close view")
        return selections, normal, inverted


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("release", "development", "out"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--square", nargs=2, action="append", required=True, metavar=("SIDE", "FITS"))
    a = parser.parse_args()
    root = a.out.resolve()
    root.mkdir(parents=True)
    for side, path in a.square:
        field = Path(path).resolve(strict=True)
        before = window.digest(field)
        old = trial(root / (field.name + "-A"), a.release.resolve(strict=True), field, int(side))
        new = trial(root / (field.name + "-B"), a.development.resolve(strict=True), field, int(side))
        window.check(before == window.digest(field), "input changed")
        window.check(all(row["sha256"] == before for row in new[0]), "mismatched field")
        window.check(old[0] == new[0], "selections differ")
        for label, a1, b1 in zip(("normal", "inverted"), old[1:], new[1:], strict=True):
            window.check(
                a1 == b1, f"1:1 {label} image differs in {sum(i != j for i, j in zip(a1, b1))} bytes"
            )
        print(
            field.name,
            "5 clicks per build within 0.01 pixel, matching targets, 1:1 and inverted views equal",
            flush=True,
        )


if __name__ == "__main__":
    main()
