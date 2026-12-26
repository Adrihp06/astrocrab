#!/bin/sh
# Builds the downloadable examples: runs astrocrab on site/sky.fits and zips the outputs next to the example scripts.
# usage: scripts/interchange_examples.sh OUTDIR     (OUTDIR outside the repository, e.g. ~/.cache/astrocrab-work/stage-6/zip)
set -eu
REPO="$(cd "$(dirname "$0")/.." && pwd)"; OUT="$1"; A="${ASTROCRAB:-astrocrab}"
case "$OUT" in /tmp/*|/dev/shm/*) echo "use a directory under ~/.cache" >&2; exit 1;; esac
rm -rf "$OUT/astrocrab-interchange"; mkdir -p "$OUT/astrocrab-interchange/data"
D="$OUT/astrocrab-interchange"
cp -r "$REPO/examples/interchange/pixinsight" "$REPO/examples/interchange/nina" "$REPO/examples/interchange/python" "$D/"
cp "$REPO/docs/interchange.md" "$D/README.md"; cp "$REPO/site/sky.fits" "$D/data/sky.fits"
# run inside data/ with a relative name, so no path of this computer is written into the files
cd "$D/data"
"$A" annotate sky.fits --offline --png marks.png --siril marks.siril.csv --ds9 marks.reg \
    --votable marks.vot --ecsv marks.ecsv --gnuastro marks.txt --csv marks.full.csv >/dev/null
"$A" identify sky.fits --pixel 50 35 --offline --report identify-d6.md >/dev/null
cd "$REPO"
rm -f "$D/python/__pycache__" -r
(cd "$OUT" && rm -f astrocrab-interchange.zip && python3 -c "import shutil;shutil.make_archive('astrocrab-interchange','zip','.','astrocrab-interchange')")
sha256sum "$OUT/astrocrab-interchange.zip"
