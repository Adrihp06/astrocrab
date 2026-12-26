#!/usr/bin/env python3
"""Real SAMP test: a temporary Astropy hub and receiver, and `astrocrab samp` as the sender.

  PYTHON_WITH_ASTROPY scripts/interchange_samp.py WORKDIR --binary PATH [--image site/sky.fits]

WORKDIR must be outside the repository (use ~/.cache/astrocrab-work/stage-6/samp). Nothing leaves this computer: the
hub listens on 127.0.0.1 and its lockfile is in WORKDIR, not in ~/.samp. What is checked: the receiver gets each message with
the right parameters and can read the file at the address it was given (also when the path has spaces); the sender's exit
code says no hub / nobody listening / receiver refused; the hub is left with no clients.
Prints a JSON summary; exits 1 if a check fails. Astropy is the reference implementation of both ends, so this is an
application test of the protocol with Astropy, not of TOPCAT or Aladin (see docs/interchange.md).
"""
import argparse, json, os, shutil, subprocess, sys, time, urllib.parse
from astropy.samp import SAMPHubServer, SAMPIntegratedClient
from astropy.table import Table

ap = argparse.ArgumentParser()
ap.add_argument("work")
ap.add_argument("--binary", required=True)
ap.add_argument("--image", default="site/sky.fits")
a = ap.parse_args()
work = os.path.abspath(a.work)
if os.path.commonpath([work, os.getcwd()]) == os.getcwd() and os.path.exists(os.path.join(os.getcwd(), ".git")):
    sys.exit("WORKDIR must be outside the repository")
shutil.rmtree(work, ignore_errors=True)
os.makedirs(work)
spaced = os.path.join(work, "with spaces #and%symbols")
os.makedirs(spaced)
lock = os.path.join(work, "lockfile")
results, checks = [], []


def check(name, ok, detail=""):
    checks.append({"check": name, "ok": bool(ok), "detail": detail})
    print(("ok   " if ok else "FAIL ") + name + (f": {detail}" if detail and not ok else ""), file=sys.stderr)


def sender(*args):
    p = subprocess.run([a.binary, "samp", "--lockfile", lock, "--timeout", "10", "--json", *args], capture_output=True, text=True, timeout=120)
    return p.returncode, (json.loads(p.stdout) if p.stdout.strip().startswith("{") else None), p.stderr


# A table with a name that has spaces, to see it arrive whole.
vot = os.path.join(spaced, "marks x.vot")
sub = subprocess.run([a.binary, "annotate", a.image, "--offline", "--votable", vot], capture_output=True, text=True)
check("annotate wrote a VOTable", sub.returncode == 0 and os.path.exists(vot), sub.stderr[-200:])
rows_written = len(Table.read(vot, format="votable"))

# 1. No hub at all.
code, doc, err = sender("clients")
check("no hub: error exit 1 and a clear message", code == 1 and "no SAMP hub" in err, err[:200])

hub = SAMPHubServer(lockfile=lock, web_profile=False, addr="127.0.0.1", port=0, pool_size=4)
hub.start()
time.sleep(1.0)
try:
    # 2. A hub and nobody listening.
    code, doc, err = sender("table", vot)
    check("hub with no receiver: exit 3, nobody listening", code == 3 and doc and doc["recipients"] == [], f"{code} {err[:100]}")

    received = []
    c = SAMPIntegratedClient(name="test-receiver", description="astrocrab test receiver", addr="127.0.0.1")
    # Connect through our lockfile and not through ~/.samp or $SAMP_HUB
    os.environ["SAMP_HUB"] = "std-lockurl:file://" + urllib.parse.quote(lock)
    c.connect()

    def on_call(private_key, sender_id, msg_id, mtype, params, extra):
        info = {"mtype": mtype, "params": params}
        if mtype == "table.load.votable":
            path = urllib.parse.unquote(urllib.parse.urlparse(params["url"]).path)
            info["rows_read"] = len(Table.read(path, format="votable"))
        received.append(info)
        c.reply(msg_id, {"samp.status": "samp.ok", "samp.result": {}})

    for mt in ("table.load.votable", "image.load.fits", "coord.pointAt.sky"):
        c.bind_receive_call(mt, on_call)
    c.bind_receive_notification("table.load.votable", lambda *x: None)

    code, doc, err = sender("clients")
    names = [x["name"] for x in (doc or {}).get("clients", [])]
    check("clients lists the receiver with its subscriptions", code == 0 and "test-receiver" in names, f"{code} {names}")

    code, doc, err = sender("table", vot)
    check("table: exit 0 and ok from the receiver", code == 0 and doc and doc["recipients"][0]["status"] == "ok", f"{code} {doc}")
    got = [r for r in received if r["mtype"] == "table.load.votable"]
    check("table: the receiver read the file at the address, spaces and symbols included",
          got and got[-1]["rows_read"] == rows_written and "%20" in got[-1]["params"]["url"] and got[-1]["params"]["url"].startswith("file:///"),
          str(got))
    check("table: name and table-id are given", got and got[-1]["params"]["name"] == "marks x.vot" and got[-1]["params"]["table-id"].startswith("astrocrab-"))

    code, doc, err = sender("image", a.image)
    got = [r for r in received if r["mtype"] == "image.load.fits"]
    check("image: delivered", code == 0 and got and got[-1]["params"]["url"].endswith("/sky.fits"), f"{code} {got}")

    code, doc, err = sender("point", "150.1056981", "2.1931705")
    got = [r for r in received if r["mtype"] == "coord.pointAt.sky"]
    check("point: delivered as decimal-degree text", code == 0 and got and float(got[-1]["params"]["ra"]) == 150.1056981 and float(got[-1]["params"]["dec"]) == 2.1931705, str(got))
    code, doc, err = sender("point", "-1", "95")
    check("point: a position that is not on the sky is refused before the hub", code == 1, err[:100])

    code, doc, err = sender("--to", "somebody-else", "point", "10", "20")
    check("--to with another name: nobody gets it (exit 3)", code == 3 and doc and doc["recipients"] == [])
    code, doc, err = sender("--to", "TEST-RECEIVER", "point", "10", "20")
    check("--to ignores case", code == 0)

    code, doc, err = sender("table", a.image)
    check("a FITS file is not sent as a table", code == 1 and "not a VOTable" in err, err[:100])
    code, doc, err = sender("image", vot)
    check("a VOTable is not sent as an image", code == 1 and "not a FITS" in err, err[:100])
    code, doc, err = sender("table", os.path.join(work, "missing.vot"))
    check("a missing file is an error", code == 1)

    # A receiver that refuses
    refuse = SAMPIntegratedClient(name="refuser", addr="127.0.0.1")
    refuse.connect()
    def on_refuse(private_key, sender_id, msg_id, mtype, params, extra):
        refuse.reply(msg_id, {"samp.status": "samp.error", "samp.result": {}, "samp.error": {"samp.errortxt": "cannot load that"}})
    refuse.bind_receive_call("table.load.votable", on_refuse)
    code, doc, err = sender("table", vot)
    st = {r["name"]: r["status"] for r in (doc or {}).get("recipients", [])}
    check("one receiver refuses: exit 2 and each one is reported", code == 2 and st.get("refuser") == "error" and st.get("test-receiver") == "ok", f"{code} {st}")
    check("the refusal text is kept", any(r.get("error") == "cannot load that" for r in (doc or {}).get("recipients", [])))
    refuse.disconnect()

    # The sender does not stay registered
    code, doc, err = sender("clients")
    check("the sender unregisters: the hub only has the receiver", [x["name"] for x in doc["clients"] if not x["name"].endswith("Hub")] == ["test-receiver"], str(doc and doc["clients"]))
    c.disconnect()
finally:
    hub.stop()
time.sleep(0.5)
code, doc, err = sender("clients")
check("a hub that has stopped: exit 1 with a message that says so", code == 1 and ("does not answer" in err or "No such file" in err or "no SAMP hub" in err), err[:200])
print(json.dumps({"astropy": __import__("astropy").__version__, "checks": checks, "passed": sum(c["ok"] for c in checks), "total": len(checks)}, indent=1))
sys.exit(0 if all(c["ok"] for c in checks) else 1)
