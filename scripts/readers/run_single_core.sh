#!/bin/sh
# One logical CPU for every reader (taskset, inherited by pools and children), one-thread API where there is one,
# every parallelism variable 1. Full image to float32 per file, then the central 256x256 crop. 4 rounds x 8 reps
# (+2 warm-up) = 32 samples, shuffled order every round. One result file per case, written as soon as the case ends.
# usage: run_single_core.sh WORK
W=${1:?work dir}
PY="$W/venv/bin/python"
ONLY="crabfits-api-1t fits-well-rayon-1 cfitsio gnuastro-lib astropy astropy-nomemmap cfitsio-debian fitsio-py fitsio-pure fitsrs wcstools astrogo-fitsio nom-tam-fits"
mkdir -p "$W/results/single_core"
for c in s_i16_plain.fits s_f32_plain.fits s_u16_bzero.fits s_i16_bscale_blank.fits s_i16_plain.fits.gz s_i16_rice_rows.fits.fz s_i16_rice_t128.fits.fz s_f32_rice_q4.fits.fz s_i16_gzip1.fits.fz s_f32_gzip2_lossless.fits.fz s_i16_hcompress.fits.fz s_u16_rice.fits.fz; do
  "$PY" -I "$(dirname "$0")/threads_study.py" "$W" speed --regimes one --cases "$c" --only $ONLY --op full --out "single_core/full_$c.csv"
  "$PY" -I "$(dirname "$0")/threads_study.py" "$W" memory --regimes one --cases "$c" --only $ONLY --repeat 3 --out "single_core/memory_$c.csv"
done
for c in s_i16_plain.fits s_f32_plain.fits s_i16_rice_t128.fits.fz s_f32_rice_q4.fits.fz s_i16_plain.fits.gz; do
  "$PY" -I "$(dirname "$0")/threads_study.py" "$W" speed --regimes one --cases "$c" --only $ONLY --op center --out "single_core/center_$c.csv"
done
