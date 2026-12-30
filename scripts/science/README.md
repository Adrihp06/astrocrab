# Reproducing the observing tests

The [protocol](../../docs/science-controls.md) defines the samples and the [results](../../docs/science-validation.md) describe their limitations. Scores are in [science-data](../../docs/science-data/). Run from the repository root in an LF checkout. A report-only check needs Python and NumPy, without network, a Rust compiler or Gnuastro.

```sh
python3 scripts/science/check-sources.py --historical
sha256sum --quiet -c docs/science-data/scores.sha256
python3 -B scripts/science/report.py --check
```

The original 146 source and protocol hashes are unchanged. Five source files have post-test edits. The release accepts negative sexagesimal declinations in the observing commands, checks the plane number in a saved selection and reserves space for desktop scroll bars. The terminal also reports how many comparison stars each calibration set retained and formats singular counts in the three new commands. These edits are listed in `release.sha256` and `after-validation.patch`. The source check uses Git to reverse the patch on temporary copies of those files and verifies the result against the original manifest. It leaves the checkout unchanged.

The scripts were run on Linux x86-64 with Rust 1.100.0, Python 3.14, NumPy 2.5.5, SciPy 1.18.1, Astropy 8.0.3, Photutils 3.2 and GNU Astronomy Utilities 0.23. Use an isolated Python environment. The two configuration files came from the Debian Gnuastro package. Their SHA-256 digests are

```text
18141f34f522ac920b0902b4bc0629c89bc505e03fd86c99417e31fa59892486  astnoisechisel.conf
84b289cbab764af88d4f994389eb00156be98a314510dd4690f73fb49a951361  gnuastro.conf
```

## Prepare the inputs once

Use Bash and an empty working directory outside the source tree. Choose a CPU allowed by your Linux affinity mask. One logical CPU and one thread were used for each timed process. Set `CFG` to the installed configuration directory and run from an account without custom Gnuastro overrides.

```bash
set -eu
work="$HOME/astrocrab-validation"
mkdir "$work"
mkdir "$work/tmp"
export TMPDIR="$work/tmp" PYTHONDONTWRITEBYTECODE=1
export OPENBLAS_NUM_THREADS=1 OMP_NUM_THREADS=1 RAYON_NUM_THREADS=1
export CARGO_TARGET_DIR="$work/target"
CPU=6
CFG=/etc/gnuastro
s=scripts/science
cargo build --locked --release --features desktop --bin astrocrab
cargo build --locked --release --example host_trial
cc -O2 scripts/readers/c/rsswrap.c -o "$work/rsswrap"
bin="$CARGO_TARGET_DIR/release/astrocrab"
rank="$CARGO_TARGET_DIR/release/examples/host_trial"
for split in pilot test; do
    python3 "$s/fields.py" "$split" --fetch --root "$work"
done
python3 "$s/hosts.py" --root "$work" --fetch
python3 "$s/verify.py" "$work"
```

Only the explicit fetch steps need access to the astronomical archives. The six images and three catalogue files used about 94 MiB on disk in this run. Keep the two compressed catalogue files as received. The SGA query records the normalized table, excluding blank lines and timestamped comments. A changed catalogue or a fallback exposure constitutes a different study. Preserve its own metadata and report that change.

## Run locally

The pilot sweep selected the fixed setting in the protocol. Preserve the test settings when reproducing the release. Use separate output folders. For a strict offline check run in a network namespace after the input and build steps.

```bash
opts=(--root "$work" --binary "$bin")
nc=(--cpu "$CPU" --nc-config "$CFG")
out="$work/scores"
mkdir -p "$out/test" "$out/pilot"
python3 "$s/diffuse.py" pilot "${opts[@]}" "${nc[@]}" --grid \
    --nulls 6 --layouts 3 --out "$out/pilot"
python3 "$s/diffuse.py" test "${opts[@]}" "${nc[@]}" --out "$out/test"
taskset -c "$CPU" python3 "$s/repeats.py" test "${opts[@]}" --out "$out/test"
taskset -c "$CPU" python3 "$s/calibrate.py" test "${opts[@]}" --out "$out/test"
taskset -c "$CPU" python3 "$s/hosts.py" --root "$work" --exe "$rank" --out "$out/test"
python3 "$s/timing.py" test "${opts[@]}" "${nc[@]}" --out "$out/test" \
    --wrapper "$work/rsswrap" --blocks 16
python3 "$s/verify.py" "$work" --scores "$out"
```

The release used CPU 6 for the timing run. The scientific runs used CPUs 4, 10, 12 and 14. They can all use one allowed CPU sequentially. The score checker tests each row against the original and allows a small tolerance for floating-point columns. It compares mask hashes on the same platform. Wall time, CPU time, memory, process load, CPU index and serialized byte counts are observations. Keep those columns for local results and avoid treating them as pass criteria.

## Smaller checks

- `night.py` creates the synthetic [five-exposure lesson](../../docs/manual/night.md) and checks it against the CLI.
- `python3 scripts/science/night_window.py "$bin" "$work/practice"` replays the desktop lesson. Run on a dedicated, network-isolated X11 display with xdotool and xwd. It uses a 1280 × 800 window on a 1600 × 1000 Xvfb screen, checks all five positions with Astropy, reopens the session and feeds the actual selection to both observing commands. Use a new directory for the results.
- `wcs.py` checks exported FITS headers against an independent Astropy transform.
- `layer.py` and `layer.cjs` exercise diffuse footprints in the Linux desktop window and Chromium. Their checks require X11 and a Playwright installation, respectively.
- The [series controls](../../docs/series.md) test the reader, window and session replay separately.
