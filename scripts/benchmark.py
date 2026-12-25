#!/usr/bin/env python3
"""Measures how often Astrocrab is right.

The objects come from catalogues it does not read, moved by a random error like that of a real
detection. It only uses the standard library.

    python3 scripts/benchmark.py sample truth.json positions.csv [SEED]
    astrocrab batch positions.csv > answers.jsonl
    python3 scripts/benchmark.py score truth.json answers.jsonl

Only host galaxies, with many more supernovae. ROWS are drawn from Asiago, and about half of them serve. The galaxies of
other samples can be avoided. Then examples/galaxies.rs asks the archives, once, and applies the rule.

    python3 scripts/benchmark.py hosts truth.json positions.csv SEED ROWS [AVOID.json ...]
"""
import json
import math
import random
import re
import statistics
import sys
import urllib.parse
import urllib.request
from collections import Counter, defaultdict
from datetime import datetime, timedelta

NOISE = 0.5  # arcseconds in each axis
VIZIER = "https://vizier.cds.unistra.fr/viz-bin/asu-tsv", "https://vizier.cfa.harvard.edu/viz-bin/asu-tsv", "https://vizier.idia.ac.za/viz-bin/asu-tsv"


def get(url, **params):
    with urllib.request.urlopen(url + "?" + urllib.parse.urlencode(params), timeout=90) as r:
        return r.read().decode("utf-8", "replace")


def vizier(table, last, n, rng, columns, **limits):
    """`n` random rows of a table with `last` rows."""
    out = []
    for _ in range(12):
        picks = ",".join(str(rng.randint(1, last)) for _ in range(150))
        for base in VIZIER:
            try:
                text = get(base, **{"-source": table, "recno": picks, "-out.max": 9999, "-out": ",".join(columns), **limits})
                if "#Table" in text or "#INFO" in text:
                    break
            except OSError:
                continue
        lines = [l for l in text.splitlines() if l and l[0] != "#"]
        if len(lines) > 3:
            names = lines[0].split("\t")
            out += [dict(zip(names, (c.strip() for c in l.split("\t")))) for l in lines[3:]]
        if len(out) >= n:
            return rng.sample(out, n)
    raise SystemExit(f"{table}: only {len(out)} rows")


def sexagesimal(ra, dec):
    f = lambda s: sum(float(x) / 60**i for i, x in enumerate(s.lstrip("+-").split()))
    return f(ra) * 15, math.copysign(f(dec), -1 if dec.startswith("-") else 1)


def moved(ra, dec, east, north):
    return (ra + east / 3600 / math.cos(math.radians(dec))) % 360, max(-90, min(90, dec + north / 3600))


def signed(r, k):
    return float(r[k] or 0) * (-1 if r["n_" + k] in ("W", "S") else 1)


def offset(r):
    """From the galaxy to the supernova, in arcseconds to the east and to the north."""
    return signed(r, "x"), signed(r, "y")


def place(r):
    return sexagesimal(r["RAJ2000"], r["DEJ2000"])


def host_of(r):
    # The galaxy lies where the offset measured by the astronomers says.
    return [r["Galaxy"], *moved(*place(r), *(-v for v in offset(r)))]


def supernovae(rows, rng, more=()):
    """Those since 1995, out of `rows` random ones, that were measured 3" or more from the centre of their galaxy."""
    sn = vizier("B/sn/sncat", 6530, rows, rng, ["SN", "Galaxy", "RAJ2000", "DEJ2000", "EpMax", "x", "n_x", "y", "n_y", *more])
    return [r for r in sn if "." in r["RAJ2000"] and r["Galaxy"] and r["EpMax"][:4] > "1995" and math.hypot(*offset(r)) >= 3]


def hosts():
    truth, positions, seed, rows, *avoid = sys.argv[2:]
    rng = random.Random(int(seed))
    seen = {plain(r["host"][0]) for f in avoid for r in json.load(open(f))}
    out = []
    for r in supernovae(int(rows), rng, ["z", "Bmag", "n_Bmag", "logD25"]):
        # One supernova for each galaxy, and only offsets with a clear direction.
        if plain(r["Galaxy"]) in seen or r["n_x"] not in ("E", "W", "") or r["n_y"] not in ("N", "S", ""):
            continue
        seen.add(plain(r["Galaxy"]))
        ra, dec = moved(*place(r), rng.gauss(0, NOISE), rng.gauss(0, NOISE))
        value = lambda k: float(r[k]) if r[k] else None
        out.append(dict(name="SN" + r["SN"], ra=ra, dec=dec, error=1.5, host=host_of(r), z=value("z"), mag=value("Bmag"),
                        diameter=r["logD25"] and round(6 * 10 ** float(r["logD25"]), 1) or None))
    json.dump(out, open(truth, "w"), indent=0)
    with open(positions, "w") as f:
        for r in out:
            f.write(f"{r['ra']:.7f},{r['dec']:.7f},{r['name']},{r['error']}\n")
    print(len(out), "supernovae")


def asteroids(n, rng):
    out = []
    while len(out) < n:
        number, day = rng.randint(1, 100_000), datetime(2024, 1, 1) + timedelta(hours=rng.randint(0, 24_000))
        text = get("https://ssd.jpl.nasa.gov/api/horizons.api", format="text", COMMAND=f"'{number};'",
                   EPHEM_TYPE="OBSERVER", CENTER="'950@399'", TLIST=f"'{day:%Y-%m-%d %H:%M}'", QUANTITIES="'1'",
                   ANG_FORMAT="DEG", EXTRA_PREC="YES")
        if "$$SOE" in text:
            ra, dec = map(float, text.split("$$SOE")[1].split("$$EOE")[0].split()[-2:])
            out.append(dict(kind="asteroid", id=str(number), ra=ra, dec=dec, error=1.0, date=f"{day:%Y-%m-%dT%H:%M:00Z}", observatory="950"))
    return out


def sample():
    rng = random.Random(int(sys.argv[4]) if len(sys.argv) > 4 else 1054)
    all_ = []

    def add(kind, rows, position, error, **extra):
        for r in rows:
            ra, dec = position(r)
            all_.append(dict(kind=kind, ra=ra, dec=dec, error=error, **{k: f(r) for k, f in extra.items()}))

    degrees = lambda r: (float(r["_RAJ2000"]), float(r["_DEJ2000"]))
    P = ["_RAJ2000", "_DEJ2000"]
    add("supernova", supernovae(600, rng)[:80], place, 1.5, id=lambda r: r["SN"], host=host_of)
    add("variable", vizier("II/366/catv2021", 600_000, 30, rng, [*P, "ASASSN-V", "Type"], Type="!=VAR"), degrees, 0.7, id=lambda r: r["ASASSN-V"])
    add("cataclysmic", vizier("B/cb/cbdata", 1400, 20, rng, [*P, "Name", "epos"], epos="1"), degrees, 1.0, id=lambda r: r["Name"])
    add("quasar", vizier("VII/258/vv10", 168_000, 30, rng, [*P, "Name", "n_RAJ2000"], n_RAJ2000="O"), degrees, 1.0, id=lambda r: r["Name"])
    add("galaxy", vizier("J/ApJS/199/26/table3", 44_599, 30, rng, [*P, "CAT"]), degrees, 1.5, id=lambda r: r["CAT"])
    now = 2026.98
    add("white dwarf", vizier("J/MNRAS/508/3877/maincat", 1_280_000, 20, rng, ["GaiaEDR3", "RA_ICRS", "DE_ICRS", "pmRA", "pmDE", "Pwd"], Pwd=">0.9"),
        lambda r: moved(float(r["RA_ICRS"]), float(r["DE_ICRS"]), float(r["pmRA"]) / 1000 * (now - 2016), float(r["pmDE"]) / 1000 * (now - 2016)),
        0.7, id=lambda r: r["GaiaEDR3"])
    all_ += asteroids(30, rng)
    for i in range(100):
        all_.append(dict(kind="nothing", id=str(i), ra=rng.uniform(0, 360), dec=math.degrees(math.asin(rng.uniform(-1, 1))), error=0.7))
    for r in all_:
        r["ra"], r["dec"] = moved(r["ra"], r["dec"], rng.gauss(0, NOISE), rng.gauss(0, NOISE))
    rng.shuffle(all_)
    for i, r in enumerate(all_):
        r["name"] = f"t{i}"
    json.dump(all_, open(sys.argv[2], "w"), indent=1)
    with open(sys.argv[3], "w") as f:
        for r in all_:
            f.write(f"{r['ra']:.7f},{r['dec']:.7f},{r['name']},{r['error']},{r.get('date', '')},{r.get('observatory', '')}\n")
    print(Counter(r["kind"] for r in all_))


GOOD = {"supernova": {"supernova", "transient"}, "variable": {"variable"}, "cataclysmic": {"variable", "transient"},
        "quasar": {"active-nucleus"}, "galaxy": {"galaxy", "active-nucleus"}, "white dwarf": {"star", "variable"}, "asteroid": {"solar-system"}}


def plain(name):
    """UGC 6495 and UGC06495 are one name, and so are E009-G10 and ESO9-10, or M+03-41-04 and MCG3-41-004."""
    name = re.sub(r"^(ESO|E)\s*(\d+)-\s*G?", r"ESO\2-", name.upper())
    name = re.sub(r"^(MCG|M)\s*([+-]?)(?=\d+-\d+-\d+)", lambda m: "MCG-" if m[2] == "-" else "MCG+", name)
    letters = re.match(r"[A-Z]*[+-]?", name.replace(" ", ""))[0]
    return letters, tuple(int(d) for d in re.findall(r"\d+", name))


def separation(a, b):
    d = math.radians(a[1]), math.radians(b[1])
    h = math.sin((d[1] - d[0]) / 2) ** 2 + math.cos(d[0]) * math.cos(d[1]) * math.sin(math.radians(b[0] - a[0]) / 2) ** 2
    return math.degrees(2 * math.asin(math.sqrt(h))) * 3600


def score():
    truth = {r["name"]: r for r in json.load(open(sys.argv[2]))}
    answers = {}
    for l in open(sys.argv[3]):
        a = json.loads(l)
        answers[a["name"]] = a
    table, hosts, misses = defaultdict(Counter), Counter(), []
    for n, t in truth.items():
        a = answers.get(n)
        c = table[t["kind"]]
        c["n"] += 1
        if a is None:
            c["no answer"] += 1
            continue
        c[a["verdict"]] += 1
        firm = [m for m in a["matches"] if m["compatible"]]
        c["found"] += bool(firm)
        if t["kind"] == "nothing":
            c["explained"] += bool(a["explanations"])
            continue
        right = any(m["kind"] in GOOD[t["kind"]] and m["reliable"] for m in firm)
        c["right"] += right
        if not right:
            misses.append((t["kind"], t["id"], f"{t['ra']:.5f} {t['dec']:.5f}", a["verdict"], sorted({f"{m['source']}:{m['class']}" for m in firm})[:7]))
        if "host" in t:
            place = t["host"][1:]
            off = separation((t["ra"], t["dec"]), place)
            # The offsets were rounded or measured from photographs: the name settles the doubtful ones.
            near = lambda h: plain(h["name"]) == plain(t["host"][0]) or separation((h["position"]["ra"], h["position"]["dec"]), place) < max(6, 0.12 * off)
            listed = a.get("possible_hosts", [])
            best = a.get("host")
            hosts["n"] += 1
            hosts["listed"] += any(map(near, listed))
            hosts["nearest is right"] += bool(listed) and near(listed[0])
            if best:
                hosts["answered"] += 1
                hosts["right"] += near(best)
                hosts["sure"] += best["sure"]
                hosts["sure and right"] += best["sure"] and near(best)
            if not (best and near(best)):
                misses.append(("host", t["id"], t["host"][0], f"{off:.0f}\"", best and [best["name"], best["separation_arcsec"], best["sure"]]))
    keys = ["n", "right", "found", "identified", "listed", "uncertain", "not_found", "inconclusive", "explained", "no answer"]
    print("| object |" + "|".join(keys) + "|\n|---" * 1 + "|---" * len(keys) + "|")
    for k, c in sorted(table.items()):
        print(f"| {k} |" + "|".join(str(c[x]) for x in keys) + "|")
    print("\nhosts:", dict(hosts))
    times, failed = defaultdict(list), Counter()
    for a in answers.values():
        for s in a["sources"]:
            times[s["source"]].append(s["ms"] / 1000)
            failed[s["source"]] += s["status"] in ("failed", "quarantined")
    print("\nsource: median s, 95 % s, failed of", len(answers))
    for s, t in sorted(times.items(), key=lambda x: -statistics.median(x[1])):
        print(f"  {s:<12} {statistics.median(t):6.1f} {sorted(t)[int(len(t) * 0.95)]:6.1f} {failed[s]:4}")
    print("\nmisses:")
    for m in sorted(misses):
        print("  ", *m)


if __name__ == "__main__":
    {"sample": sample, "score": score, "hosts": hosts}[sys.argv[1]]()
