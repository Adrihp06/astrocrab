#!/bin/sh
# Use ASTROCRAB to select the 0.6.3 executable of this checkout (the public v0.6.2 build also passes).
set -eu
cd "$(dirname "$0")/../site"
cli=${ASTROCRAB:-astrocrab}
cache=${XDG_CACHE_HOME:-"$HOME/.cache"}
mkdir -p "$cache"
work=$(mktemp -d "$cache/astrocrab-site.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
"$cli" --version
cmp ../assets/logo.svg logo.svg
export ASTROCRAB_DATA="$work/data" XDG_CONFIG_HOME="$work/config"
"$cli" image field.fits --json > "$work/image.json"
"$cli" image sky.fits > "$work/frame.txt"
"$cli" detect sky.fits > "$work/sky.csv" 2> "$work/sky.log"
"$cli" detect sky.fits --json --threads 1 > "$work/sky.jsonl" 2> "$work/json.log"
python3 - "$work" <<'PYTHON'
import csv
import json
import re
import sys
from pathlib import Path

work = Path(sys.argv[1])
image = json.loads((work / 'image.json').read_text())
assert image['width_pixels'] == 192 and image['height_pixels'] == 160
assert image['date'] is None
home = Path('index.html').read_text()
samples = dict(re.findall(r'<samp id="(.*?)">(.*?)</samp>', home, re.S))
assert (work / 'frame.txt').read_text().rstrip() == samples['image-output']
assert (work / 'sky.log').read_text().startswith(samples['detect-output'])
rows = list(csv.DictReader((work / 'sky.csv').open()))
records = [json.loads(line) for line in (work / 'sky.jsonl').read_text().splitlines()]
assert len(records) == len(rows) == 72
assert all(row['name'] == item['name'] and row.keys() == item.keys()
           for row, item in zip(rows, records))
assert records[0]['flags'] == ['edge']
for row in (rows[0], rows[5]):
    cells = ''.join(f'<td>{row[key]}</td>' for key in ('name', 'ra', 'dec', 'flags'))
    assert cells in home
plain = re.sub(r'<[^>]+>', '', home)
assert f"astrocrab look {rows[5]['ra']} +{rows[5]['dec']} --error 0.3 --partial 0" in plain
assert rows[5]['error_arcsec'] == '0.0522' and rows[5]['flags'] == ''
PYTHON
if [ -n "${ASTROCRAB_DEV:-}" ]; then
    "$ASTROCRAB_DEV" cutout sky.fits 150.1 2.2 --size 45 --no-survey -o "$work/local.png"
    test -s "$work/local.png"
fi
"$cli" detect field.fits > "$work/sources.csv"
diff -u sources.csv "$work/sources.csv"
python3 regions_ds9.py < sources.csv > "$work/field.reg"
diff -u field.reg "$work/field.reg"
if printf 'x,y,name\nnan,5,d1\n' | python3 regions_ds9.py > "$work/bad.reg" 2>/dev/null; then
    exit 1
fi
test ! -s "$work/bad.reg"
# Exercise batch column selection without providing any positions to query.
head -n 1 sources.csv > "$work/empty.csv"
"$cli" batch "$work/empty.csv" --image field.fits > "$work/answers.jsonl"
test ! -s "$work/answers.jsonl"
