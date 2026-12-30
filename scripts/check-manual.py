"""Validate the static site's local URLs and collect optional external links."""

import csv
import json
from math import floor
from statistics import median
import sys
from pathlib import Path
from urllib.parse import unquote, urlsplit

from bs4 import BeautifulSoup

root = Path(__file__).resolve().parents[1] / "site"
pages = {
    path: BeautifulSoup(path.read_text(), "html.parser")
    for path in root.rglob("*.html")
}
external = set()
seen = set()
todo = [root / "index.html"]
while todo:
    path = todo.pop()
    if path in seen:
        continue
    seen.add(path)
    page = pages[path]
    if path.is_relative_to(root / "examples"):
        # A saved offline page made by `astrocrab view`: its own policy must refuse every request.
        csp = page.find("meta", attrs={"http-equiv": "Content-Security-Policy"})
        assert csp and "default-src 'none'" in csp["content"], path
        assert not page.select("script[src], link, iframe, form, [src^=http]"), path
        assert "http://" not in path.read_text().replace("http://www.w3.org", ""), path
        for tag in page.select("a[href]"):
            url = urlsplit(tag["href"])
            assert url.scheme == "https" and "noopener" in tag.get("rel", []), (path, url)
            external.add(url.geturl())
        continue
    ids = [tag["id"] for tag in page.select("[id]")]
    assert len(set(ids)) == len(ids), path
    assert len(page.select("main")) == len(page.select("h1")) == 1, path
    assert (
        page.html["lang"] == "en" and page.title and not page.select("img:not([alt])")
    ), path
    assert not page.select("em i, i, pre pre"), path
    for tag in page.select("[href], [src]"):
        url = urlsplit(tag.get("href") or tag["src"])
        if url.scheme:
            assert url.scheme == "https", url
            external.add(url.geturl())
            continue
        target = (path.parent / unquote(url.path)).resolve() if url.path else path
        assert target.is_relative_to(root) and target.is_file(), (path, target)
        if target in pages:
            todo.append(target)
            if url.fragment:
                assert pages[target].find(id=unquote(url.fragment)), (path, url)
assert seen == set(pages), pages.keys() - seen
# Regression: the reader page must carry every row of the downloadable CSV, in ten tables.
rows = list(csv.DictReader((root / "examples/readers/single-core-full-read.csv").open()))
readers_page = pages[root / "manual/readers.html"]
tables = [t for t in readers_page.select("table") if t.select_one("th") and t.select_one("th").get_text() == "Reader"]
cells = [[c.get_text() for c in tr.select("td")] for t in tables for tr in t.select("tbody tr")]
assert len(rows) == 102 and len(tables) == 10 and len(cells) == len(rows), (len(rows), len(tables), len(cells))
for r in rows:
    assert any(c[1:3] == [r["median_ms"], r["p95_ms"]] for c in cells), r
assert all(a["href"].split("/")[-2:][0] != "blob" or "." in a["href"].split("/")[-1]
           for a in readers_page.select('a[href*="github.com/Adrihp06/astrocrab/blob/"]')), "a folder linked with /blob/"

# Require the published evidence and check every reported timing against
# the raw samples, including the interpolated 95th percentile.
measurements = root / "manual/imaging-data"
files = {p.name for p in (root.parent / "docs/imaging-data").glob("*.json")}
downloads = {Path(a["href"]).name for page in pages.values()
             for a in page.select('a[href^="imaging-data/"][download]')}
assert files == downloads == {p.name for p in measurements.glob("*.json")}
for name in files:
    assert (measurements / name).read_bytes() == (root.parent / "docs/imaging-data" / name).read_bytes()

def image_samples(name):
    return json.loads((measurements / f"view-{name}.json").read_bytes())

def verify_interaction(row, summary, samples):
    n = len(samples)
    ordered = sorted(samples)
    rank = (n - 1) * 0.95
    low = floor(rank)
    p95 = ordered[low] + (rank - low) * (ordered[min(n-1, low+1)] - ordered[low])
    assert n == summary["n"] == int(row[1])
    for key, cell, measured in (("median_ms", row[2], median(samples)), ("p95_ms", row[3], p95)):
        assert float(cell) == summary[key] and abs(float(cell) - measured) <= 0.0051, (row, key, measured)

large = image_samples("100mp")
compressed = image_samples("compressed")
assert large["available_cpus"] == compressed["available_cpus"] and len(large["available_cpus"]) == 1
assert large["sha256_binary"] == compressed["sha256_binary"]
view_rows = [[c.get_text() for c in tr.select("td")]
             for tr in pages[root / "manual/large-images.html"].select("tbody tr")]
assert len(view_rows) == 5
for row, doc in ((view_rows[0], large), (view_rows[-1], compressed)):
    verify_interaction(row, doc["open_at_native_scale"], [r["ready_ms"] for r in doc["startup_runs"]])
    assert doc["max_open_rss_mib"] == max(r["peak_rss_mib"] for r in doc["startup_runs"])
    assert doc["max_open_display_error"] == 0
for row, label in zip(view_rows[1:-1], ("pan", "invert", "contrast"), strict=True):
    verify_interaction(row, large[label], large["interactions_ms"][label])
picks = image_samples("picking")
assert {(p["mode"], p["dpi_scale"]) for p in picks} == {
    (mode, dpi) for mode in ("full", "tiles") for dpi in (1, 1.25, 1.5, 2)
}
assert sum(p["samples"] for p in picks) == 2_500_000
assert all(p["clicks"] == 5 and p["max_error"] == 0 for p in picks)

# The development page links to small, local copies of the benchmark evidence.
# Full-read latency and single-process RSS come from different experiments.
data = root / "manual/reader-latency-data"
sources = root.parent / "docs/reader-latency-data"
study = pages[root / "manual/reader-latency.html"]
downloads = {a["download"] for a in study.select("a[download]")}
assert downloads == {f.name for f in sources.iterdir() if f.is_file()}
for name in downloads:
    assert (data / name).read_bytes() == (sources / name).read_bytes(), name



def csv_rows(name):
    with (data / name).open() as f:
        return list(csv.DictReader(f))


def check_values(row, expected):
    numbers = [v for col in row.select("td")[1:] for v in col.get_text().split(" → ")]
    for actual, value in zip(numbers, expected, strict=True):
        if value == "":
            assert actual == "—", row
        else:
            # Tables round to two or three decimal places. CSVs keep more digits.
            places = len(actual.partition(".")[2])
            assert abs(float(actual) - float(value)) <= 0.5 * 10**-places + 1e-6, (row, value)


# Pair each row with its own file, even when two readers' timings are close.
images = {
    "INT16": "s_i16_plain.fits",
    "FLOAT32": "s_f32_plain.fits",
    "Unsigned 16-bit via BZERO": "s_u16_bzero.fits",
    "INT16, BSCALE, BZERO and BLANK": "s_i16_bscale_blank.fits",
    "Rice, INT16 rows": "s_i16_rice_rows.fits.fz",
    "Rice, INT16, 128 × 128 tiles": "s_i16_rice_t128.fits.fz",
    "Rice, unsigned 16-bit": "s_u16_rice.fits.fz",
    "Rice, quantized FLOAT32": "s_f32_rice_q4.fits.fz",
    "HCOMPRESS, INT16": "s_i16_hcompress.fits.fz",
    "GZIP_1, INT16": "s_i16_gzip1.fits.fz",
    "GZIP_2, lossless FLOAT32": "s_f32_gzip2_lossless.fits.fz",
    "External gzip, INT16": "s_i16_plain.fits.gz",
    "WISE W2, original": "02659r140-w2-int-1b.fits",
    "WISE W2, external gzip": "02659r140-w2-int-1b.fits.gz",
    "Legacy Surveys, original": "sky.fits",
    "Legacy Surveys, external gzip": "sky.fits.gz",
}
primary, reuse, repeat, protocol, cli, window, comparison = study.select("table")
runs = csv_rows("timings.csv")
peaks = {r["image"]: r for r in runs if r["series"] == "isolated"}
assert len(peaks) == 16 and set(peaks) == set(images.values())
for series, table, count in (("full", primary, 16), ("reuse", reuse, 4), ("repeat", repeat, 3)):
    results = {r["image"]: r for r in runs if r["series"] == series and r["epoch"] == "subsequent"}
    table_rows = table.select("tbody tr")
    assert len(table_rows) == count
    for row in table_rows:
        name = images[row.td.get_text()]
        sample = results.pop(name)
        values = [sample[k] for k in ("ref_p50_ms", "cand_p50_ms", "ref_p95_ms", "cand_p95_ms")]
        if series == "full":
            values += [peaks[name][k] for k in ("ref_peak_mib", "cand_peak_mib")]
        check_values(row, values)

commands = {(r["command"], r["build"]): r for r in csv_rows("commands.csv")}
for row in cli.select("tbody tr"):
    name = row.td.code.get_text().split()[0]
    pair = [commands.pop((name, version)) for version in ("v0.6.3", "development")]
    check_values(row, [r[key] for key in ("p50_ms", "p95_ms", "peak_mib") for r in pair])
assert not commands

frames = csv_rows("window.csv")
for row, name in zip(window.select("tbody tr"), ("s_i16_plain.fits", "big3900.fits", "02659r140-w2-int-1b.fits", "sky.fits"), strict=True):
    pair = [[r for r in frames if r["file"] == name and r["variant"] == v] for v in ("A", "B")]
    assert all(len(group) == 10 for group in pair)
    detections, = {r["detections"] for group in pair for r in group}
    values = [median(float(r[k]) for r in group) for k in ("first_ms", "ready_ms", "peak_mib") for group in pair]
    check_values(row, [*values, detections])

readers = ("crabfits-api-1t", "fits-well-rayon-1", "cfitsio-debian", "gnuastro-lib", "astropy", "astropy-nomemmap")
contrast = {(r["image"], r["reader"]): r for r in csv_rows("contrast.csv")}
assert len(contrast) == 13 * len(readers)
for row, name in zip(comparison.select("tbody tr"), list(images.values())[:13], strict=True):
    check_values(row, [contrast.pop((name, reader))["p50_ms"] for reader in readers])
assert not contrast
print(f"{len(seen)} reachable pages, {len(external)} external URLs")
if "--urls" in sys.argv:
    print(*sorted(external), sep="\n")
