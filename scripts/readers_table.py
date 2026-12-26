#!/usr/bin/env python3
"""Turns the consolidated reader study CSV into the tables of docs/manual/readers.md and the downloadable CSV of the site.

  python3 scripts/readers_table.py STUDY.csv

Only the numbers of the CSV are used. The tables replace the text between the two markers of docs/manual/readers.md,
and site/examples/readers/single-core-full-read.csv is rewritten (sorted by file, then by median)."""
import csv, re, sys
from pathlib import Path

root = Path(__file__).resolve().parents[1]
READERS = {
    "crabfits-api-1t": "crabfits (Astrocrab), 1 thread",
    "fits-well-rayon-1": "fits-well 0.5.0, 1 rayon thread",
    "fitsio-pure": "fitsio-pure 0.31.3 (Rust)",
    "fitsrs": "fitsrs 0.4.1 (Rust)",
    "cfitsio": "CFITSIO 4.6.2, C, -O3, static",
    "cfitsio-debian": "CFITSIO 4.6.2, C, Debian package",
    "gnuastro-lib": "Gnuastro 0.23, C library",
    "astropy": "Astropy 8.0.3, memmap",
    "astropy-nomemmap": "Astropy 8.0.3, no memmap",
    "fitsio-py": "fitsio 1.4.2 (Python, CFITSIO)",
    "wcstools": "WCSTools (C)",
    "astrogo-fitsio": "astrogo/fitsio (Go)",
    "nom-tam-fits": "nom-tam-fits (Java)",
}
CASES = {
    "s_i16_plain.fits": "16-bit integer, uncompressed",
    "s_i16_bscale_blank.fits": "16-bit integer with BSCALE, BZERO and BLANK",
    "s_u16_bzero.fits": "unsigned 16-bit (BZERO 32768)",
    "s_f32_plain.fits": "32-bit float, uncompressed",
    "s_i16_plain.fits.gz": "16-bit integer, whole file gzip",
    "s_i16_rice_rows.fits.fz": "16-bit integer, tile-compressed Rice, row tiles",
    "s_i16_rice_t128.fits.fz": "16-bit integer, tile-compressed Rice, 128-pixel tiles",
    "s_i16_gzip1.fits.fz": "16-bit integer, tile-compressed GZIP 1",
    "s_f32_rice_q4.fits.fz": "32-bit float, tile-compressed Rice, quantised (q4)",
    "s_f32_gzip2_lossless.fits.fz": "32-bit float, tile-compressed GZIP 2, lossless",
}
rows = [r for r in csv.DictReader(open(sys.argv[1])) if r["file"]]
assert all(r["validation"] == "exact" and r["operation"] == "full" for r in rows)
by = {}
for r in rows:
    by.setdefault(r["file"], []).append(r)
loads = [float(r["load1"]) for r in rows]
out = ["name,case,reader,samples,median_ms,p95_ms,mad_ms,single_read_peak_rss_mib,load1".replace("name,", "file,")]
md = []
for f in CASES:
    rs = sorted(by[f], key=lambda r: float(r["median_ms"]))
    md.append(f"### {CASES[f]}\n\nFile `{f}`, 4096 × 4096 pixels. Sorted by median.\n")
    md.append("| Reader | Median ms | p95 ms | MAD ms | Peak RSS MiB |\n|---|--:|--:|--:|--:|")
    for r in rs:
        md.append(f"| {READERS[r['configuration']]} | {r['median_ms']} | {r['p95_ms']} | {r['mad_ms']} | {r['single_read_peak_RSS_MiB']} |")
        out.append(",".join([f, '"' + CASES[f] + '"', r["configuration"], r["n"], r["median_ms"], r["p95_ms"], r["mad_ms"], r["single_read_peak_RSS_MiB"], r["load1"]]))
    md.append("")
page = root / "docs/manual/readers.md"
s = page.read_text()
new = "<!--TABLES-->\n" + "\n".join(md) + "\n<!--/TABLES-->"
s = re.sub(r"<!--TABLES-->.*<!--/TABLES-->", lambda m: new, s, flags=re.S)
page.write_text(s)
d = root / "site/examples/readers"
d.mkdir(parents=True, exist_ok=True)
(d / "single-core-full-read.csv").write_text("\n".join(out) + "\n")
print(len(rows), "rows;", "load1", min(loads), "to", max(loads))
