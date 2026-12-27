"""Host assignment under incomplete coverage. Use the existing ranker, offline.
Read the protocol before fetching. Never copy a catalogue to the public site.
"""

import argparse
import csv
import gzip
import hashlib
import json
import math
import runpy
import subprocess
from pathlib import Path
from urllib.request import Request, urlopen

import numpy as np
from diffuse import store
from fields import checksum
from scipy.spatial import cKDTree

BASE = "https://vizier.cfa.harvard.edu/"
INPUTS = {
    "sncat.dat.gz": BASE + "ftp/cats/B/sn/sncat.dat.gz",
    "pgc.dat.gz": BASE + "ftp/cats/vii/237/pgc.dat.gz",
    "sga.tsv": BASE
    + "viz-bin/asu-tsv?-source=J/ApJS/269/3/sga2020&-out=PGC,RAJ2000,DEJ2000,D26,b/a,PA,z-LEDA&-out.max=500000",
}
REPO = Path(__file__).resolve().parents[2]
# Use exactly the name normalization used to split the previous study.
plain = runpy.run_path(str(REPO / "scripts" / "benchmark.py"))["plain"]


def sources(root, fetch):
    root.mkdir(exist_ok=True, parents=True)
    metadata = {}
    for name, url in INPUTS.items():
        path = root / name
        # The VizieR header contains the request time. Hash the table alone.
        if fetch and not path.exists():
            req = Request(
                url,
                headers={
                    "User-Agent": "Astrocrab-science-validation/0.7 (https://github.com/Adrihp06/astrocrab)"
                },
            )
            with urlopen(req, timeout=140) as f:
                raw = f.read(64 * 1024**2 + 1)
            if len(raw) > 64 * 1024**2:
                raise ValueError(f"{name} exceeds input budget")
            if name.endswith(".tsv"):
                raw = b"\n".join(l for l in raw.splitlines() if not l.startswith(b"#") and l.strip()) + b"\n"
                if not raw.startswith(b"PGC\tRAJ2000"):
                    raise ValueError("unexpected SGA columns")
            elif raw[:2] != b"\x1f\x8b":
                raise ValueError("expected compressed catalogue")
            with path.open("xb") as f:
                f.write(raw)
        with path.open("rb") if name.endswith(".tsv") else gzip.open(path) as f:
            rows = sum(1 for _ in f) - (3 if name.endswith(".tsv") else 0)
        metadata[name] = {"source": url, "sha256": checksum(path), "rows": rows}
        print(name, rows, metadata[name]["sha256"], flush=True)
    (root / "files.json").write_text(json.dumps(metadata, indent=2) + "\n")
    for item, n in zip(metadata.values(), [6530, 983261, 383620]):
        if item["rows"] != n:
            raise ValueError(f"catalogue length changed, expected {n}")


def number(s, sentinel=None):
    if not s.strip():
        return None
    n = float(s)
    return None if n == sentinel else n


def degrees(ra, dec):
    def sex(s):
        return int(s[:2]) + int(s[2:4]) / 60.0 + float(s[4:]) / 3600.0

    return (15.0 * sex(ra)) % 360.0, (-1.0 if dec[0] == "-" else 1.0) * sex(dec[1:])


def offset(ra, dec, x, y):
    return ((ra + x / 3600.0 / math.cos(math.radians(dec))) % 360.0, dec + y / 3600.0)


def unit(ra, dec):
    a, d = np.deg2rad(ra), np.deg2rad(dec)
    return np.stack((np.cos(a) * np.cos(d), np.sin(a) * np.cos(d), np.sin(d)), axis=-1)


def arcsec(p, q):
    return math.degrees(2 * math.asin(min(1.0, np.linalg.norm(unit(*p) - unit(*q)) / 2))) * 3600.0


def events(sn_path):
    with gzip.open(sn_path, "rt", encoding="latin-1") as f:
        for i, s in enumerate(f, 1):
            s = s.rstrip("\r\n").ljust(200)
            name = "SN" + s[2:8].strip()
            galaxy = s[11:25].strip()
            if not galaxy or not s[40:50].strip() or not s[51:60].strip():
                continue
            if s[115:117].strip() not in ("E", "W", "") or s[125] not in "NS " or s[124] != " ":
                continue
            x, y = number(s[109:115]), number(s[118:124])
            if x is None or y is None:
                continue
            if (x and not s[115:117].strip()) or (y and s[125] == " "):
                continue
            x *= -1 if "W" in s[115:117] else 1
            y *= -1 if s[125] == "S" else 1
            sep = math.hypot(x, y)
            if sep < 3.0 or s[145:149] < "1996" or not s[145:149].isdigit() or s[8] == "?":
                continue
            pos = degrees(s[40:50], s[50:60])
            centre = offset(*pos, -x, -y)
            if abs(centre[1]) >= 89.9:
                continue
            mag = number(s[97:102]) if s[96] == " " else None
            yield {
                "row": i,
                "name": name,
                "key": plain(galaxy),
                "centre": centre,
                "pos": pos,
                "tolerance": max(6.0, 0.12 * sep),
                "blue": mag,
                "category": "missing" if mag is None else "B>=16" if mag >= 16.0 else "B<16",
            }


def independent(root):
    avoided = set()
    for part in ("development", "test"):
        with (REPO / "docs" / "hosts" / (part + ".csv")).open() as f:
            avoided.update(row[2] for row in csv.reader(f))
    rows = list(events(root / "sncat.dat.gz"))
    known = [e for e in rows if e["name"] in avoided]
    with gzip.open(root / "sncat.dat.gz", "rt", encoding="latin-1") as f:
        catalogue = {("SN" + s[2:8].strip()): plain(s[11:25].strip()) for s in f if s[11:25].strip()}
    used = {key for name, key in catalogue.items() if name in avoided}
    print("Avoiding", len(used), "prior galaxy identifiers", flush=True)
    # Screen aliases by distance as well as by identifier.
    centres = [e["centre"] for e in known]
    # The original sky lists also give positions for events with no usable
    # centre under this study's stricter direction and epoch cuts.
    for part in ("development", "test"):
        with (REPO / "docs" / "hosts" / (part + ".csv")).open() as f:
            centres.extend((float(a), float(d)) for a, d, *_ in csv.reader(f))
    vec = np.empty((len(rows) + len(centres), 3))
    vec[: len(centres)] = unit(*np.array(centres).T)
    n = len(centres)
    chord = 2 * math.sin(math.radians(20.0 / 3600) / 2)
    result = []
    for e in rows:
        if e["name"] in avoided or e["key"] in used:
            continue
        v = unit(*e["centre"])
        if np.any(np.linalg.norm(vec[:n] - v, axis=1) < chord):
            continue
        used.add(e["key"])
        vec[n] = v
        n += 1
        # Independent 0.5 arcsec error in each tangent direction. A change
        # in another row can never change this event's displacement.
        seed = hashlib.sha256(("astrocrab:host:" + e["name"]).encode("ascii")).digest()
        rng = np.random.default_rng(int.from_bytes(seed[:8], "big"))
        e["query"] = offset(*e["pos"], *rng.normal(0.0, 0.5, 2))
        result.append(e)
    print(
        "Previously seen names",
        len(avoided),
        "under current cuts",
        len(known),
        "retained",
        len(result),
        flush=True,
    )
    return result


def pgc(path):
    with gzip.open(path, "rt", encoding="latin-1") as f:
        for s in f:
            if not s[12:20].strip() or not s[21:27].strip():
                continue
            a, d = degrees(s[12:20], s[20:27])
            size, ratio, pa = number(s[36:41], 9.99), number(s[50:54], 9.99), number(s[63:67], 999.0)
            yield (
                a,
                d,
                3.0 * 10**size if size is not None else None,
                10**-ratio if ratio is not None else None,
                pa,
                None,
            )


def sga(path):
    with path.open() as f:
        for j, s in enumerate(f):
            if j < 3:
                continue
            _, ra, dec, d, r, pa, z = s.strip("\r\n").split("\t")
            width = number(d)
            yield (
                float(ra),
                float(dec),
                30.0 * width if width and width > 0 else None,
                number(r),
                number(pa),
                (number(z) if (number(z) or 0.0) > 0 else None),
            )


def near(root, events):
    points = unit(*np.array([e["query"] for e in events]).T)
    rows = [[] for _ in events]
    # Match the 90 arcmin cones in sources/*.toml. Same angular distance at both poles.
    chord = 2 * math.sin(math.radians(1.5) / 2)
    for src, iterator in [("pgc", pgc(root / "pgc.dat.gz")), ("sga", sga(root / "sga.tsv"))]:
        sky = np.fromiter(iterator, dtype=np.dtype((np.float64, 6)))
        tree = cKDTree(unit(sky[:, 0], sky[:, 1]))
        for output, indices in zip(rows, tree.query_ball_point(points, chord, return_sorted=True)):
            for idx in indices:
                ra, dec, radius, ratio, pa, z = [float(v) if np.isfinite(v) else None for v in sky[idx]]
                output.append(
                    {
                        "source": src,
                        "name": f"{src}{idx}",
                        "ra": ra,
                        "dec": dec,
                        "radius": radius,
                        "ratio": ratio,
                        "angle": pa,
                        "z": z,
                        "reliable": True,
                    }
                )
        del sky, tree
    return rows


def trials(events, lists):
    for e, galaxies in zip(events, lists):
        # A nearby field galaxy counts as crowding even when the ranker
        # subsequently excludes it. Merge rows closer than 10" for this count.
        if galaxies:
            vectors = unit(*np.array([(r["ra"], r["dec"]) for r in galaxies]).T)
            limit = 2 * math.sin(math.radians(e["tolerance"] / 3600.0) / 2)
            inside = np.linalg.norm(vectors - unit(*e["centre"]), axis=1) <= limit
            near = vectors[
                np.linalg.norm(vectors - unit(*e["query"]), axis=1)
                <= 2 * math.sin(math.radians(1.0 / 60) / 2)
            ]
            e["crowded"] = int(
                any(
                    np.linalg.norm(near - p, axis=1).max() > 2 * math.sin(math.radians(10.0 / 3600) / 2)
                    for p in near
                )
            )
        else:
            inside = []
            e["crowded"] = 0
        others = [r for r, exclude in zip(galaxies, inside) if not exclude]
        for trial, group, gap in [
            ("pair", galaxies, []),
            ("no_sga", [r for r in galaxies if r["source"] != "sga"], ["sga"]),
            ("withheld", others, []),
            ("outage", [], ["sga", "pgc"]),
        ]:
            yield e, trial, {"query": e["query"], "galaxies": group, "missing": gap}


def run(root, exe, out):
    events = independent(root)
    rows = near(root, events)
    work = list(trials(events, rows))
    # Communicate of order 100 MiB in smaller groups and keep the test
    # runner independent of the identities of the hosts.
    scores = []
    for start in range(0, len(work), 64):
        cases = work[start : start + 64]
        lines = "".join(json.dumps(t, allow_nan=False) + "\n" for _, _, t in cases)
        p = subprocess.run([exe], input=lines, capture_output=True, check=True, text=True)
        replies = p.stdout.splitlines()
        assert len(replies) == len(cases)
        for (e, kind, t), reply in zip(cases, replies):
            value = json.loads(reply)
            possible = value["possible"]
            best = value["best"]

            def agree(g, e=e):
                return arcsec((g["ra"], g["dec"]), e["centre"]) <= e["tolerance"]

            sure = bool(best and best["sure"])
            if t["missing"] or (best and best["alternatives"]):
                assert not sure
            if kind == "outage":
                assert not best
            # One id per event, no archive rows or full names redistributed.
            scores.append(
                {
                    "case": e["row"],
                    "blue": e["category"],
                    "crowded": e["crowded"],
                    "trial": kind,
                    "supplied": len(t["galaxies"]),
                    "available": int(any(agree(g) for g in t["galaxies"])),
                    "listed": int(any(agree(g["position"]) for g in possible)),
                    "multiple": int(len(possible) > 1),
                    "answered": int(bool(best)),
                    "sure": int(sure),
                    "agrees": int(bool(best and agree(best["position"]))),
                    "overlaps": int(bool(best and best["alternatives"])),
                }
            )
    store(out / "hosts.csv", scores)
    print("Rows", len(scores), flush=True)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--root", type=Path, required=True)
    p.add_argument("--fetch", action="store_true")
    p.add_argument("--exe", type=Path)
    p.add_argument("--out", type=Path)
    args = p.parse_args()
    root = args.root / "hosts"
    sources(root, args.fetch)
    if args.exe and args.out:
        args.out.mkdir(exist_ok=True, parents=True)
        run(root, args.exe.resolve(strict=True), args.out)
