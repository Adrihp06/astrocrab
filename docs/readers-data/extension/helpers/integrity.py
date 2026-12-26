"""DATASUM/CHECKSUM of the tile-compressed files (fpack writes both) as written, and with one byte flipped in the middle
of the file (data). crabfits `check`, CFITSIO fits_verify_chksum (own runner), astfits --verify (Gnuastro 0.23). Pinned by the caller."""
import csv, glob, json, os, re, subprocess, sys
W = sys.argv[1]
env = dict(os.environ, LD_LIBRARY_PATH=W + "/cfitsio/lib")
genv = dict(os.environ, LD_LIBRARY_PATH=W + "/gnuastro-root/usr/lib/x86_64-linux-gnu")
rows = []
def tools(f, hdu):
    out = {}
    for name, cmd, e in (("crabfits", [W + "/bin/readers-harness", "crabfits", f, str(hdu), "check", "f32", "1", "0", "1", "-"], env),
                         ("cfitsio", [W + "/bin/cfitsio_runner", f, str(hdu), "check", "f32", "1", "0", "1", "-"], env)):
        p = subprocess.run(cmd, capture_output=True, text=True, env=e)
        m = re.search(r'"data":"?([^",]*)"?,"(?:whole|hdu)":"?([^",]*)"?', p.stdout)
        out[name] = ("data=%s whole=%s" % (m.group(1), m.group(2))) if m else p.stdout.strip()[:80]
    p = subprocess.run([W + "/gnuastro-root/usr/bin/astfits", "-q", "--verify", "--minmapsize=1000000000", "--hdu=%d" % hdu, f], capture_output=True, text=True, env=genv)
    t = p.stdout + p.stderr
    d = re.search(r"DATASUM:\s+(\w+)", t); c = re.search(r"CHECKSUM:\s+(\w+)", t)
    out["astfits"] = "data=%s whole=%s (exit %d)" % (d and d.group(1), c and c.group(1), p.returncode)
    return out
files = sorted(glob.glob(W + "/data/*.fz"))
for f in files:
    for variant in ("as written", "one data byte flipped"):
        g = f
        if variant != "as written":
            g = W + "/dmg/" + os.path.basename(f)
            b = bytearray(open(f, "rb").read())
            b[len(b) // 2 + 5] ^= 0x40
            open(g, "wb").write(b)
        r = tools(g, 1)
        rows.append(dict(file=os.path.basename(f), variant=variant, **r))
        if g != f:
            os.remove(g)
with open(W + "/results/integrity.csv", "w", newline="") as fh:
    wr = csv.DictWriter(fh, fieldnames=list(rows[0])); wr.writeheader(); wr.writerows(rows)
print(len(rows), "rows")
