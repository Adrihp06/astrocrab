#!/bin/sh
# Example for N.I.N.A.'s "External Script" instruction (Linux/macOS form). The Windows form is astrocrab-after-capture.cmd.
#
# What is documented by N.I.N.A.: the "External Script" instruction starts a custom executable file in the sequence.
# What we do NOT assume: any argument, environment variable or placeholder that N.I.N.A. might pass. Nothing here reads
# them. The script takes the image to mark from the command it is given by YOU, or from the newest FITS in a folder you
# fix below. Test it from a terminal before putting it in a sequence.
#
# usage: astrocrab-after-capture.sh [IMAGE.fits]
set -eu
ASTROCRAB="${ASTROCRAB:-astrocrab}"
WATCH_DIR="${ASTROCRAB_WATCH_DIR:-$HOME/Pictures/NINA}"     # edit: where the camera folder is
OUT_DIR="${ASTROCRAB_OUT_DIR:-$HOME/astrocrab-marks}"

if [ "$#" -ge 1 ]; then
    image="$1"
else
    image=$(ls -t "$WATCH_DIR"/*.fits 2>/dev/null | head -n 1 || true)
fi
[ -n "${image:-}" ] && [ -f "$image" ] || { echo "astrocrab: no FITS image to mark" >&2; exit 1; }

mkdir -p "$OUT_DIR"
base=$(basename "$image" .fits)
# --offline: no network in the middle of a session. Outputs are new files; the capture is only read.
"$ASTROCRAB" annotate "$image" --offline --png "$OUT_DIR/$base.png" --ds9 "$OUT_DIR/$base.reg" \
    --siril "$OUT_DIR/$base.siril.csv" --votable "$OUT_DIR/$base.vot"
echo "astrocrab: marks of $image in $OUT_DIR"
