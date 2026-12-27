# Reproducing the reader measurements

Run these commands from the repository root in Bash on Linux. See the [results and limitations](../../docs/reader-latency.md). The A/B tests need a checkout with the v0.6.3 tag, stable Rust, Git, tar, taskset and Python 3.11 or later. This run used Python 3.14.5, NumPy 2.5.5 and fitsio 1.4.2 with CFITSIO 4.060. Use an empty working directory on a filesystem with room for builds, about 325 MiB of inputs and a temporary copy of one decoded image. Choose allowed CPU numbers for this host. See `lscpu -e=CPU,CORE` for physical core IDs.

## Inputs and reference

Set `WISE` to the directory containing the W2 Level 1b frames identified in [the 128 Nemesis example](../moving_real_nemesis.py). The reader tests use [one exposure from IRSA](https://irsa.ipac.caltech.edu/ibe/data/wise/merge/merge_p1bm_frm/9r/02659r/140/02659r140-w2-int-1b.fits). The time and motion checks use all four. To run only synthetic tests, omit both arguments after `"$D/data"` in the fixture command. Use the WISE frames already on disk. The regression checks below run without remote catalogue queries.

```bash
set -euo pipefail
export D="$HOME/.cache/reader-trial"
mkdir -p "$(dirname "$D")"
mkdir "$D"
mkdir "$D/tmp"
export TMPDIR="$D/tmp" P95="$D" READER_AB_CPUS=0,2,4,6
export OPENBLAS_NUM_THREADS=1 OMP_NUM_THREADS=1 RAYON_NUM_THREADS=1
cpu=8
S=scripts/reader-ab
field=02659r140-w2-int-1b.fits
python3 -I "$S/fixtures.py" "$D/data" "$WISE/$field" site/sky.fits > "$D/inputs.txt"
REF=v0.6.3 bash "$S/build.sh"
pair=("$D/bin/reader-ab-ref" "$D/bin/reader-ab-cand")
for cpus in "$cpu" "$READER_AB_CPUS"; do
  python3 -I "$S/pixels.py" "$D/data" "${pair[@]}" "$cpus" > "$D/pixels-$cpus.csv"
done
cmp "$D/pixels-$cpu.csv" "$D/pixels-$READER_AB_CPUS.csv"
```

Headers written by CFITSIO may include a time stamp. Compare the pixel digests as well as the file manifest. The compressed reference is the restored image. A lossy decoder cannot be checked against the unquantized data. The separate edge test uses an independent CFITSIO writer and reader, odd dimensions, cuts across tile boundaries and several planes of a cube.

```bash
CARGO_TARGET_DIR="$D/demo" cargo build --locked --release -p crabfits --example dump
for cpus in "$cpu" "$READER_AB_CPUS"; do
  taskset -c "$cpus" python3 -I "$S/edges.py" "$D/demo/release/examples/dump" "$D/tmp" > "$D/edges-$cpus.csv"
done
cmp "$D/edges-$cpu.csv" "$D/edges-$READER_AB_CPUS.csv"
```

## Timings

The reader uses the available CPU count inside its taskset. The order alternates ABBA and BAAB. Each letter starts a fresh process. Warm the page cache by reading the bytes first and keep the first reading separate within every process. Leave host memory settings and shared caches alone. The summary gives latency in milliseconds, memory in MiB and the number of blocks with a lower candidate median. The single-read run is for memory. For tail latency use the longer runs.

```bash
measure_pair() {
  local name=$1
  shift
  python3 -I "$S/matrix.py" "$D/data" "$D/$name" "${pair[@]}" "$@"
}
types='^s_(i16_(plain|bscale_blank|rice_rows|rice_t128|hcompress|gzip1)|f32_(plain|rice_q4|gzip2_lossless)|u16_bzero|u16_rice)\.fits(\.fz)?$'
measure_pair full --cpu "$cpu" --blocks 12 --reps 11
python3 -I "$S/faults.py" "$D/full" > "$D/faults.csv"
python3 -I "$S/check_blocks.py" "$D/full" > "$D/sensitivity.csv"
measure_pair isolated --cpu "$cpu" --blocks 3 --reps 1
measure_pair crops --cpu "$cpu" --blocks 10 --reps 9 --mode center256 --match '^(?!.*\.gz$)'
measure_pair reuse --cpu "$cpu" --blocks 8 --reps 9 --mode into --match "($types)|(^02659.*fits$)"
measure_pair four --cpu "$READER_AB_CPUS" --blocks 6 --reps 7 --match "$types"
measure_pair repeat --cpu "$READER_AB_CPUS" --blocks 24 --reps 11 --match '^s_(i16_plain|f32_plain|u16_bzero)\.fits$'
```

The optional shared-binary control uses both readers in the same build. The OS starts each variant by a different hard link to that executable. Keep the CPU and measurement code unchanged. The control checks the sensitivity of results to binary layout.

```bash
python3 -I "$S/paired.py" "$D/paired"
pair=("$D/paired/reader-ab-ref" "$D/paired/reader-ab-cand")
python3 -I "$S/pixels.py" "$D/data" "${pair[@]}" "$cpu" > "$D/paired-pixels.csv"
cmp "$D/pixels-$cpu.csv" "$D/paired-pixels.csv"
measure_pair shared --cpu "$cpu" --blocks 6 --reps 7 --match 'gzip|\.gz$|rice_rows|i16_plain|f32_plain'
```

The `repeat` run above is a second set of four-core tests. Run `python3 -I "$S/check_blocks.py" "$D/repeat"` to calculate the range of median and p95 changes when leaving out one block at a time.

## Other readers

The comparison uses the [reader harness](../readers/) with its own Rust lockfile and identical, freshly allocated output types for all eligible readers. Use the same Python environment with Astropy 8.0.3. On a Debian machine with the development libraries for CFITSIO, Gnuastro and WCSLIB available in the system paths, the following commands build only the runners this study needs. The measurements used the Debian 4.6.2 and 0.23 libraries. The driver also accepts extracted Debian libraries under `$D/gnuastro-root`.

```bash
ln -s "$(python3 -I -c 'import sys; print(sys.prefix)')" "$D/venv"
CARGO_TARGET_DIR="$D/tools" cargo build --locked --release --manifest-path scripts/readers/rust/Cargo.toml
cp "$D/tools/release/readers-harness" "$D/bin/"
cc -O2 scripts/readers/c/rsswrap.c -o "$D/bin/rsswrap"
cc -O3 -DNDEBUG -DENGINE='"cfitsio-debian"' scripts/readers/c/cfitsio_runner.c -lcfitsio -lm -o "$D/bin/cfitsio_debian_runner"
cc -O3 scripts/readers/c/gnuastro_runner.c -lgnuastro -lm -o "$D/bin/gnuastro_runner"
python3 -I "$S/contrast.py" "$D" "$D/data" "$D/contrast" --cpu "$cpu" --blocks 6 --reps 8 --match '(^s_.*fits(\.fz|\.gz)?$)|(^02659.*fits$)'
```

The table covers passing readers only. Check `contrast/summary.csv` for excluded cases and `contrast/samples.csv` for the timing of each repetition. All validators run outside the timed part. A reader must supply every physical float32 value in the expected order.

## Commands and window

Set `BASE` and `TEST` to absolute paths to the 0.6.3 and development executables, built with `cargo build --release --locked` on the same machine. The CLI comparison uses the rsswrap executable built above. Set `DESKTOP_BASE` and `DESKTOP_TEST` to the corresponding executables built with `--features desktop`. The window tests need a fresh Xvfb with no window manager, X11 tools including xwd, xdotool and xclip, and a software OpenGL driver. Node generates the same seeded field used in the browser tests.

```bash
taskset -c "$cpu" python3 -I "$S/wise.py" "$BASE" "$TEST" "$WISE"
python3 -I "$S/cli.py" "$BASE" "$TEST" "$D/bin/rsswrap" "$D/data/$field.gz" "$D/commands.csv" 30 "$cpu" --wise
node scripts/view-browser-check.cjs --field-only "$D/data/big3900.fits"
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe LP_NUM_THREADS=2
display=(xvfb-run -a -s '-screen 0 1600x1000x24' taskset -c "$READER_AB_CPUS" python3 -I)
"${display[@]}" "$S/window.py" "$DESKTOP_TEST" "$D/window" --pending "$D/data/s_i16_plain.fits"
"${display[@]}" "$S/zoom.py" "$DESKTOP_BASE" "$DESKTOP_TEST" "$D/zoom" --square 4096 "$D/data/s_i16_plain.fits" --square 3900 "$D/data/big3900.fits"
"${display[@]}" "$S/paint.py" "$DESKTOP_BASE" "$DESKTOP_TEST" "$D/paint" "$D/data/s_i16_plain.fits" site/sky.fits "$WISE/$field" "$D/data/big3900.fits" --blocks 5
```

The window checks compare the time of the first frame that contains a non-uniform field with that of the measured view and its inspector. The caller captures the displayed area with xwd, including capture time in both numbers. Wait for one warm-up per version and ten measured launches per version and image. Keep the window manager, screen size, software renderer and CPU allocation fixed.
