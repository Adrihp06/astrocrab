#!/usr/bin/env python3
"""Exercise the desktop viewer under an isolated X11 display with local data.

xvfb-run -a -s '-screen 0 1600x1000x24' python3 -I scripts/reader-ab/window.py \
    ./target/release/astrocrab NEW_OUTPUT_DIRECTORY

Requires xdotool, xwd and xclip. Uses the default 1280x800 window, scaling 1, no
window manager, and a fresh output directory. The query stand-in runs the same
identify program with --offline. No catalogues or network access are needed.
"""

import argparse
import ctypes as C
import ctypes.util
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

MOCK = """#!/usr/bin/env python3
import json, os, sys, time
with open("calls.jsonl","a") as f:
    print(json.dumps([os.getpid(), *sys.argv[1:]]), file=f, flush=True)
if os.path.exists("delay"):
    # A query may close its output pipe early. Esc must still work.
    os.close(1)
    time.sleep(20)
    sys.exit(1)
time.sleep(0.65)
os.execv(os.environ["CHECK_CLI"], [os.environ["CHECK_CLI"], *sys.argv[1:], "--offline"])
"""


def check(ok, why):
    if not ok:
        raise RuntimeError(why)


def wait_for(checker, why, timeout=8):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = checker()
        if result:
            return result
        time.sleep(0.025)
    raise RuntimeError(why)


def close_window(wid):
    """Send only this viewer a normal WM_DELETE_WINDOW, even without a window manager."""

    class ClientMessage(C.Structure):
        _fields_ = [
            ("type", C.c_int),
            ("serial", C.c_ulong),
            ("sent", C.c_int),
            ("display", C.c_void_p),
            ("window", C.c_ulong),
            ("kind", C.c_ulong),
            ("format", C.c_int),
            ("data", C.c_long * 5),
            ("padding", C.c_long * 24),
        ]

    x = C.CDLL(ctypes.util.find_library("X11") or "libX11.so.6")
    x.XOpenDisplay.restype = C.c_void_p
    x.XInternAtom.restype = C.c_ulong
    d = C.c_void_p(x.XOpenDisplay(None))
    check(d.value, "could not open display")
    try:
        ev = ClientMessage(type=33, display=d, window=wid, format=32)
        ev.kind = x.XInternAtom(d, b"WM_PROTOCOLS", 0)
        ev.data[0] = x.XInternAtom(d, b"WM_DELETE_WINDOW", 0)
        check(x.XSendEvent(d, C.c_ulong(wid), 0, C.c_long(0), C.byref(ev)), "close failed")
        x.XSync(d, 0)
    finally:
        x.XCloseDisplay(d)


def window_of(proc):
    result = subprocess.run(
        ["xdotool", "search", "--onlyvisible", "--all", "--pid", str(proc.pid), "--name", "Astrocrab View"],
        capture_output=True,
        text=True,
        timeout=4,
    )
    if result.returncode == 0:
        return int(result.stdout.splitlines()[0])
    check(proc.poll() is None, "viewer exited before mapping the window")
    return None


def shot(root, wid, name):
    subprocess.run(
        ["xwd", "-silent", "-screen", "-id", str(wid), "-out", root / (name + ".xwd")], check=True, timeout=5
    )


@contextmanager
def viewer(root, binary, field, tag, *flags):
    logs = root / (tag + ".log")
    mock = root / "query.py"
    env = dict(
        os.environ,
        CI="true",
        CHECK_CLI=str(binary),
        ASTROCRAB_VIEW_QUERY_PROGRAM=str(mock),
        WINIT_X11_SCALE_FACTOR="1",
    )
    env.pop("WAYLAND_DISPLAY", None)
    with (
        logs.open("xb") as err,
        subprocess.Popen(
            [binary, "-v", "view", field, "--window", "--threads", "1", *flags],
            env=env,
            cwd=root,
            stdout=subprocess.DEVNULL,
            stderr=err,
        ) as proc,
    ):
        try:
            yield proc, logs
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(4)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()


def interaction(root, binary, field, offline):
    tag = "offline" if offline else "query"
    flags = ["--offline"] if offline else []
    calls = root / "calls.jsonl"

    def count():
        return len(calls.read_text().splitlines()) if calls.is_file() else 0

    def request(n):
        wait_for(lambda: count() >= n, "Query did not run")
        child, *args = json.loads(calls.read_text().splitlines()[n - 1])
        check(args[0] == "identify" and args[args.index("--threads") + 1] == "1", "threads changed")
        i = args.index("--pixel")
        check(args[i + 1 : i + 3] == ["50.263", "34.660"], "wrong target")
        return Path("/proc") / str(child)

    with viewer(root, binary, field, tag, *flags) as (proc, log):
        wid = wait_for(lambda: window_of(proc), "no window")
        wait_for(lambda: "72 detections; the window is ready" in log.read_text(), "wrong field")
        time.sleep(0.4)

        def action(*args):
            subprocess.run(["xdotool", *map(str, args)], check=True, timeout=4)
            time.sleep(0.16)

        def key(key):
            # Ctrl may be released in the same frame as the letter.
            action("key", "--clearmodifiers", "--delay", "1" if "+" in key else "20", key)

        def click(x, y):
            action("mousemove", "--window", wid, x, y)
            action("click", "1")

        def save():
            n = len(list(root.glob("sky.selection*.json")))
            key("ctrl+e")
            name = root / ("sky.selection" + (f"-{n}" if n else "") + ".json")
            wait_for(lambda: name.exists() and name.stat().st_size, f"no export {name}")
            return json.loads(name.read_text())

        action("windowfocus", wid)
        if offline:
            action("mousemove", "--window", wid, 430, 426)
            action("click", "--repeat", 3, 4)
            action("mousedown", 1)
            action("mousemove", "--window", wid, 493, 461)
            action("mouseup", 1)
            key("f")
        key("slash")
        action("type", "--delay", "60", "d6")
        click(940, 142)
        chosen = save()
        check(
            chosen["mark"]["name"] == "d6" and chosen["target_pixel"] == {"x": 50.263, "y": 34.66},
            "wrong selected centre",
        )
        check(chosen["sha256"] == digest(field) and chosen["sky"] is not None, "unverified selection")
        # Check the selection JSON and the clipboard of this private Xvfb.
        expected = [
            "astrocrab",
            "identify",
            "sky.fits",
            *flags,
            "--threads",
            "1",
            "--pixel",
            "50.263",
            "34.660",
        ]
        check(chosen["command"] == " ".join(expected), "saved command changed offline or thread settings")
        click(1200, 156)
        copied = subprocess.check_output(["xclip", "-selection", "clipboard", "-out"], text=True, timeout=3)
        check(copied == chosen["command"], "copied command differs from the selection")
        if offline:
            answer = subprocess.check_output([binary, *copied.split()[1:], "--json"], cwd=root, timeout=5)
            check(
                json.loads(answer)["measurement"]["source"]["name"] == "d6", "offline command changed source"
            )
        check(not count(), "opening or inspecting a point ran a query")
        shot(root, wid, tag)
        key("shift+q")
        time.sleep(0.25)
        check(not count(), "a modified shortcut ran a query")
        key("q")
        if offline:
            time.sleep(0.35)
            check(not count(), "offline permitted a query")
            key("ctrl+q")  # The framework's quit shortcut on Linux.
        else:
            first = request(1)
            click(700, 150)
            wait_for(lambda: not first.exists(), "offline stand-in failed to exit")
            time.sleep(0.25)
            away = save()
            check(
                away["target_pixel"] != chosen["target_pixel"] and away["live_report"] is None,
                "reply appeared on a different pixel",
            )
            click(430, 426)
            back = save()
            check(back["target_pixel"] == chosen["target_pixel"], "selection lost after returning")
            check(back["live_report"] is not None, "no reply kept for d6")
            (root / "delay").touch()
            key("q")
            child = request(2)
            key("Escape")
            wait_for(lambda: not child.exists(), "Esc left a query running", 3)
            key("q")
            child = request(3)
            close_window(wid)
        check(proc.wait(4) == 0, "window closed with an error")
        if not offline:
            wait_for(lambda: not child.exists(), "closing left a query running", 3)
        print(tag, "ok", flush=True)


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def close_preview(root, binary, field):
    """Test early dismissal on a field large enough to keep measurement busy."""
    before = digest(field)
    with viewer(root, binary, field, "pending", "--offline") as (proc, log):
        wid = wait_for(lambda: window_of(proc), "no preview window")
        wait_for(lambda: "preview texture ready" in log.read_text(), "no preview emitted")
        subprocess.run(["xdotool", "windowfocus", str(wid)], check=True, timeout=3)
        check("the window is ready" not in log.read_text(), "use a larger field to test early dismissal")
        subprocess.run(["xdotool", "key", "--clearmodifiers", "Escape"], check=True, timeout=3)
        check(proc.wait(4) == 0, "could not close the preview")
        check("the window is ready" not in log.read_text(), "close reached the interactive window")
    check(before == digest(field), "closing the preview changed the input")
    print("early close ok", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument(
        "--pending", type=Path, help="large FITS image for closing before measurements finish"
    )
    args = parser.parse_args()
    root, binary = args.output.resolve(), args.binary.resolve(strict=True)
    root.mkdir(parents=True)
    field = root / "sky.fits"
    shutil.copyfile(Path(__file__).resolve().parents[2] / "site" / "sky.fits", field)
    before = digest(field)
    mock = root / "query.py"
    mock.write_text(MOCK)
    mock.chmod(0o700)
    if args.pending:
        close_preview(root, binary, args.pending.resolve(strict=True))
    interaction(root, binary, field, True)
    interaction(root, binary, field, False)
    with viewer(root, binary, root / "missing.fits", "missing", "--offline") as (proc, log):
        check(proc.wait(10) != 0 and "missing.fits" in log.read_text(), "missing input not reported")
    check(before == digest(field) and not list(root.glob("*.html")), "input changed or HTML was written")
    print("error handling, FITS integrity and output checks ok", flush=True)


if __name__ == "__main__":
    main()
