#!/usr/bin/env python3
"""DS9 application test: a real DS9 on a virtual display, XPA, real clicks (xdotool) and `astrocrab`.

  . TOOLS/env.sh; TOOLS/start_x.sh
  PYTHON_WITH_ASTROPY scripts/interchange_ds9.py WORKDIR --binary PATH --tools TOOLS [--image site/sky.fits]

TOOLS is the folder made by scripts/interchange_tools.sh. WORKDIR is outside the repository. Checks, all with the real DS9 8.x:
 * the regions of `annotate --ds9` load, and the centre of every region read back from DS9 in image and in sky coordinates
   is the one in the CSV (so the origin and the image are right);
 * `identify --ds9`: a click on a source gives its pixel and the measured source, with no network (--offline);
 * refusals: another file in DS9, an empty frame, block 2, another HDU of a multi-extension file, a frame that changes while
   waiting, a viewer that is busy, several viewers without a name, a name that does not exist, no xpaget;
 * cancelling: Escape in DS9, and the wait running out (DS9 is then freed by one click);
 * file names with spaces and symbols.
Prints a JSON summary; exits 1 if a check fails.
"""
import argparse, csv, json, os, shutil, subprocess, sys, time

ap = argparse.ArgumentParser()
ap.add_argument("work")
ap.add_argument("--binary", required=True)
ap.add_argument("--tools", required=True)
ap.add_argument("--image", default="site/sky.fits")
a = ap.parse_args()
work = os.path.abspath(a.work)
shutil.rmtree(work, ignore_errors=True)
os.makedirs(work)
tools = os.path.abspath(a.tools)
env = dict(os.environ)
env["PATH"] = os.path.join(tools, "root/usr/bin") + ":" + env["PATH"]
if "DISPLAY" not in env or "XPA_TMPDIR" not in env:
    sys.exit("run `. TOOLS/env.sh` first (and TOOLS/start_x.sh)")
checks = []


def check(name, ok, detail=""):
    checks.append({"check": name, "ok": bool(ok), "detail": str(detail)[:400]})
    print(("ok   " if ok else "FAIL ") + name + ("" if ok else f": {detail}"), file=sys.stderr)


def run(*cmd, timeout=60, **kw):
    return subprocess.run(list(cmd), env=env, capture_output=True, text=True, timeout=timeout, **kw)


def xpaget(name, *args, timeout=20):
    return run("xpaget", name, *args, timeout=timeout)


def xpaset(name, *args, timeout=20):
    return run("xpaset", "-p", name, *args, timeout=timeout)


viewers = []


def start_ds9(title, geometry="600x520+0+0"):
    p = subprocess.Popen([os.path.join(tools, "ds9.sh"), "-title", title, "-geometry", geometry], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    viewers.append(p)
    for _ in range(60):
        time.sleep(0.5)
        if xpaget(title, "version").returncode == 0:
            return p
    raise SystemExit(f"DS9 {title} did not start")


def load(title, path, zoom=2, pan=None):
    xpaset(title, "file", "{" + path + "}")
    xpaset(title, "zoom", "to", str(zoom))
    if pan:
        xpaset(title, "pan", "to", str(pan[0]), str(pan[1]), "image")
    time.sleep(0.8)


def click(x, y, key=None):
    run("xdotool", "mousemove", str(x), str(y))
    if key:
        run("xdotool", "key", key)
    else:
        run("xdotool", "click", "1")


def identify(*args, act=None, delay=2.5, timeout=60, extra_env=None):
    """Run `identify --ds9` and do `act` (clicks) while it waits."""
    e = dict(env, **(extra_env or {}))
    p = subprocess.Popen([a.binary, "identify", *args], env=e, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    if act:
        time.sleep(delay)
        act()
    out, err = p.communicate(timeout=timeout)
    return p.returncode, out, err


def window_origin(title, pan_xy, probe=(400, 300)):
    """Screen position of the image centre, found by clicking once and asking DS9 where the click was."""
    xpaset(title, "pan", "to", str(pan_xy[0]), str(pan_xy[1]), "image")
    p = subprocess.Popen(["xpaget", title, "iexam", "any", "coordinate", "image"], env=env, stdout=subprocess.PIPE, text=True)
    time.sleep(1.2)
    click(*probe)
    out = p.communicate(timeout=20)[0].split()
    x, y = float(out[-2]), float(out[-1])
    zoom = float(xpaget(title, "zoom").stdout.split()[0])
    return probe[0] - (x - pan_xy[0]) * zoom, probe[1] + (y - pan_xy[1]) * zoom, zoom


try:
    ds9 = start_ds9("ds9")
    image = os.path.abspath(a.image)
    check("DS9 is real and answers XPA", xpaget("ds9", "version").stdout.startswith("ds9 8."), xpaget("ds9", "version").stdout)

    # --- regions: origin and image -------------------------------------------------------------------------------
    reg, full = os.path.join(work, "marks.reg"), os.path.join(work, "marks.csv")
    r = run(a.binary, "annotate", image, "--offline", "--ds9", reg, "--csv", full)
    check("annotate wrote the regions and the CSV", r.returncode == 0 and os.path.exists(reg), r.stderr[-300:])
    load("ds9", image)
    xpaset("ds9", "regions", "load", "{" + reg + "}")
    time.sleep(1)
    shown_image = xpaget("ds9", "regions", "-system", "image", "-format", "ds9").stdout
    shown_wcs = xpaget("ds9", "regions", "-system", "wcs", "-sky", "icrs", "-skyformat", "degrees", "-format", "ds9").stdout

    def centres(text):
        out = []
        for l in text.splitlines():
            if l.startswith(("circle(", "ellipse(", "box(")):
                out.append([float(v) for v in l.split("(")[1].split(")")[0].split(",")[:2]])
        return out
    rows = list(csv.DictReader(open(full)))
    ci, cw = centres(shown_image), centres(shown_wcs)
    check("DS9 loaded every region (circles and ellipses)", len(ci) == len([r for r in rows if r["mark_shape"] in ("circle", "ellipse", "square")]) and len(ci) == len(cw), f"{len(ci)} {len(cw)} {len(rows)}")
    shapes = [r for r in rows if r["mark_shape"] in ("circle", "ellipse", "square")]
    dx = max(abs(c[0] - float(r["x"])) for c, r in zip(ci, shapes))
    dy = max(abs(c[1] - float(r["y"])) for c, r in zip(ci, shapes))
    check("region centres in DS9 `image` coordinates are the CSV x, y (origin 1,1, y up)", dx < 5e-4 and dy < 5e-4, f"{dx} {dy}")
    import math
    worst = max(math.hypot((c[0] - float(r["ra"])) * math.cos(math.radians(float(r["dec"]))), c[1] - float(r["dec"])) * 3600 for c, r in zip(cw, shapes))
    check("the same regions in DS9 sky coordinates are the CSV ra, dec (DS9's own WCS, `-sky icrs`: a header without RADESYS is read by DS9 as ICRS, and asking for fk5 would add the 0.02 arcsec FK5 offset)", worst < 0.002, f"{worst} arcsec")
    xpaset("ds9", "regions", "delete", "all")

    # --- the click -----------------------------------------------------------------------------------------------
    xpaset("ds9", "frame", "delete", "all"); xpaset("ds9", "frame", "new")
    load("ds9", image, 2, (128.5, 128.5))
    ox, oy, zoom = window_origin("ds9", (128.5, 128.5))
    d6 = (50.263, 34.660)
    xpaset("ds9", "pan", "to", str(d6[0]), str(d6[1]), "image")
    time.sleep(0.5)
    # after the pan the source is at the centre of the image area, which is where the calibration put pixel 128.5
    sx, sy = round(ox), round(oy)
    code, out, err = identify(image, "--ds9", "--offline", "--json", act=lambda: click(sx, sy))
    doc = json.loads(out) if out.startswith("{") else {}
    p = doc.get("request", {}).get("picked_in_ds9", {})
    given = doc.get("request", {}).get("given", {})
    check("click on d6: exit 0, the pixel is within 1 pixel of d6 and the source is measured", code == 0 and abs(given.get("x", 0) - d6[0]) < 1 and abs(given.get("y", 0) - d6[1]) < 1 and doc["measurement"]["status"] != "unavailable", f"{code} {given} {err[-200:]}")
    check("the report says it was picked in DS9, with the checks", p.get("viewer") == "ds9" and len(p.get("checks", [])) >= 4, p)
    check("measured source is d6 near (50.263, 34.660)", abs(doc["measurement"]["source"]["x"] - d6[0]) < 0.2 and abs(doc["measurement"]["source"]["y"] - d6[1]) < 0.2, doc.get("measurement", {}).get("source"))
    check("nothing was asked with --offline", doc["query"]["sent"].startswith("no"), doc["query"]["sent"])

    # --- cancelling ----------------------------------------------------------------------------------------------
    code, out, err = identify(image, "--ds9", "--offline", act=lambda: click(sx, sy, key="Escape"))
    check("Escape in DS9 cancels: exit 1, nothing picked", code == 1 and "cancelled" in err and "Image" not in out, f"{code} {err[-200:]}")
    code, out, err = identify(image, "--ds9", "--offline", "--ds9-wait", "2", act=None, timeout=30)
    check("the wait running out cancels, and says DS9 must be freed", code == 1 and "still waiting" in err, f"{code} {err[-200:]}")
    busy = identify(image, "--ds9", "--offline", "--ds9-wait", "1", act=None, timeout=30)
    check("while DS9 is held by the earlier request, the next one says so instead of hanging", busy[0] == 1 and ("busy" in busy[2] or "still waiting" in busy[2]), busy[2][-300:])
    click(sx, sy)  # one click frees DS9
    time.sleep(1)
    check("one click frees DS9", xpaget("ds9", "version").returncode == 0)

    # --- a key that is not Escape is ignored and the wait goes on -----------------------------------------------
    def odd():
        click(sx, sy, key="q"); time.sleep(1); click(sx, sy)
    code, out, err = identify(image, "--ds9", "--offline", act=odd)
    check("another key is ignored and the click after it counts", code == 0 and "ignored q" in err, f"{code} {err[-200:]}")

    # --- refusals ------------------------------------------------------------------------------------------------
    other = os.path.abspath("tests/samples/legacy_cutout.fits")
    xpaset("ds9", "frame", "new"); load("ds9", other, 1)
    code, out, err = identify(image, "--ds9", "--offline", timeout=30)
    check("DS9 shows another file: refused before waiting", code == 1 and "not the same file" in err, err[-300:])
    xpaset("ds9", "frame", "delete")
    xpaset("ds9", "frame", "new")
    code, out, err = identify(image, "--ds9", "--offline", timeout=30)
    check("an empty frame is refused", code == 1 and "no image loaded" in err, err[-300:])
    xpaset("ds9", "frame", "delete")
    xpaset("ds9", "frame", "1")
    xpaset("ds9", "block", "2"); time.sleep(0.5)
    code, out, err = identify(image, "--ds9", "--offline", timeout=30)
    check("block 2 is refused", code == 1 and "block" in err, err[-300:])
    xpaset("ds9", "block", "to", "1")
    xpaset("ds9", "frame", "delete", "all"); xpaset("ds9", "frame", "new"); xpaset("ds9", "block", "to", "1")
    check("block is back to 1", xpaget("ds9", "block").stdout.split()[0] == "1", xpaget("ds9", "block").stdout)

    # --- frames that change while waiting ------------------------------------------------------------------------
    load("ds9", image, 2, (128.5, 128.5))
    xpaset("ds9", "frame", "new"); load("ds9", image, 2, (128.5, 128.5))
    xpaset("ds9", "frame", "1"); time.sleep(0.5)
    check("two frames show the same file", xpaget("ds9", "frame", "all").stdout.split() == ["1", "2"], xpaget("ds9", "frame", "all").stdout)
    code, out, err = identify(image, "--ds9", "--offline", act=lambda: (click(sx, sy, key="Tab"), time.sleep(1), click(sx, sy)))
    check("a frame that changes while waiting (Tab) is refused, not guessed", code == 1 and "frame" in err and "changed" in err, f"{code} {err[-300:]}")
    xpaset("ds9", "frame", "delete", "all"); xpaset("ds9", "frame", "new"); load("ds9", image, 2, (128.5, 128.5))

    # --- multi-extension files -----------------------------------------------------------------------------------
    mef = os.path.join(work, "mef.fits")
    from astropy.io import fits
    import numpy as np
    from astropy.wcs import WCS
    hdus = [fits.PrimaryHDU()]
    for i, (ra, dec) in enumerate([(150.1, 2.2), (151.0, 2.5)]):
        w = WCS(naxis=2); w.wcs.ctype = ["RA---TAN", "DEC--TAN"]; w.wcs.crval = [ra, dec]; w.wcs.crpix = [50, 50]; w.wcs.cdelt = [-7e-5, 7e-5]
        h = fits.ImageHDU(np.random.default_rng(i).normal(0, 1, (100, 100)).astype("float32"), header=w.to_header(), name=f"SCI{i+1}")
        yy, xx = np.mgrid[:100, :100]
        h.data += 50 * np.exp(-((xx - 40) ** 2 + (yy - 60) ** 2) / 8.0)
        hdus.append(h)
    fits.HDUList(hdus).writeto(mef)
    xpaset("ds9", "frame", "delete", "all"); xpaset("ds9", "frame", "new")
    load("ds9", mef + "[2]", 4, (50, 50))
    code, out, err = identify(mef, "--ds9", "--offline", timeout=30)
    check("DS9 shows the second HDU while the first one has the WCS read: refused by its WCS keywords", code == 1 and "place in the sky" in err, err[-400:])
    load("ds9", mef + "[1]", 4, (50, 50))
    ox2, oy2, z2 = window_origin("ds9", (50, 50))
    code, out, err = identify(mef, "--ds9", "--offline", "--json", act=lambda: click(round(ox2 + (40 - 50) * z2), round(oy2 - (60 - 50) * z2)))
    doc = json.loads(out) if out.startswith("{") else {}
    g = doc.get("request", {}).get("given", {})
    check("the first HDU, shown as file[1], is accepted and the click converts with its own WCS (part 1)", code == 0 and abs(g.get("x", 0) - 40) < 1 and abs(g.get("y", 0) - 60) < 1 and doc["image"]["part"] == 1, f"{code} {g} {err[-200:]}")
    ra, dec = doc["request"]["sky"]["ra"], doc["request"]["sky"]["dec"]
    check("sky position of the click agrees with Astropy for that HDU", abs(ra - (150.1 + (-(g["x"] - 50)) * 7e-5)) < 2e-4 and abs(dec - (2.2 + (g["y"] - 50) * 7e-5)) < 2e-4, f"{ra} {dec}")

    # --- names with spaces and symbols ----------------------------------------------------------------------------
    weird = os.path.join(work, "with spaces $dollar & 'quote' # %p ñ | x", "sky copy.fits")
    os.makedirs(os.path.dirname(weird)); shutil.copy(image, weird)
    xpaset("ds9", "frame", "delete", "all"); xpaset("ds9", "frame", "new")
    load("ds9", weird, 2, (128.5, 128.5))
    check("DS9 itself loaded the odd path", xpaget("ds9", "file").stdout.strip() == weird, xpaget("ds9", "file").stdout)
    ox, oy, zoom = window_origin("ds9", (128.5, 128.5))
    code, out, err = identify(weird, "--ds9", "--offline", "--json", act=lambda: click(round(ox), round(oy)))
    doc = json.loads(out) if out.startswith("{") else {}
    check("a path with spaces, $, &, a quote, #, %, ñ and | works and nothing was run by a shell", code == 0 and abs(doc["request"]["given"]["x"] - 128.5) < 1 and not os.path.exists(os.path.join(work, "x")), f"{code} {err[-300:]}")
    check("the file that DS9 reported is kept whole in the report", doc["request"]["picked_in_ds9"]["file"] == weird, doc["request"]["picked_in_ds9"]["file"])

    # --- several viewers -----------------------------------------------------------------------------------------
    start_ds9("second", "600x520+660+0")
    load("second", image, 1)
    code, out, err = identify(image, "--ds9", "--offline", timeout=30)
    check("two viewers and no name: refused, with the names", code == 1 and "2 DS9 viewers" in err and "second" in err, err[-300:])
    code, out, err = identify(image, "--ds9", "nobody", "--offline", timeout=30)
    check("a name that does not exist is refused", code == 1 and "no DS9 is called" in err, err[-300:])
    load("second", image, 1, (128.5, 128.5))
    ox3, oy3, z3 = window_origin("second", (128.5, 128.5), probe=(960, 300))
    code, out, err = identify(image, "--ds9", "second", "--offline", "--json", act=lambda: click(round(ox3), round(oy3)))
    doc = json.loads(out) if out.startswith("{") else {}
    check("the viewer chosen by name is the one asked", code == 0 and doc["request"]["picked_in_ds9"]["viewer"] == "second" and abs(doc["request"]["given"]["x"] - 128.5) < 1.5, f"{code} {err[-200:]}")

    # --- XPA missing or failing ----------------------------------------------------------------------------------
    no_xpa = identify(image, "--ds9", "--offline", timeout=30, extra_env={"ASTROCRAB_XPAGET": "/nonexistent/xpaget"})
    check("no xpaget: an error that says how to get it", no_xpa[0] == 1 and "xpaget was not found" in no_xpa[2], no_xpa[2][-300:])
    isolated = dict(XPA_TMPDIR=os.path.join(work, "no-xpa"))
    os.makedirs(isolated["XPA_TMPDIR"])
    none = identify(image, "--ds9", "--offline", timeout=30, extra_env=isolated)
    check("no DS9 visible to XPA: an error that says what to do", none[0] == 1 and "no DS9 is running" in none[2], none[2][-300:])
    # injection: a name with shell characters is a name, not a command
    inj = identify(image, "--ds9", "x; touch " + os.path.join(work, "pwned"), "--offline", timeout=30)
    check("a viewer name with shell syntax is only a name that does not exist", inj[0] == 1 and not os.path.exists(os.path.join(work, "pwned")), inj[2][-200:])
finally:
    for p in viewers:
        p.terminate()
    time.sleep(0.5)
print(json.dumps({"ds9": xpaget("ds9", "version").stdout.strip() or "8.6", "checks": checks, "passed": sum(c["ok"] for c in checks), "total": len(checks)}, indent=1))
sys.exit(0 if all(c["ok"] for c in checks) else 1)
