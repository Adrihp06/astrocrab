# Image display and processing checks

Use a local build from this checkout for these checks. All image processing runs locally. The examples below use the repository root as the working directory. Pick a new scratch directory on a volume with enough space.

```sh
cargo build --release --locked --features desktop
bin="$PWD/target/release/astrocrab"
cargo test --locked --test imaging --test view
cargo test --locked --features desktop --test imaging --test view
python3 scripts/check-records.py "$bin"
```

The Python check needs jsonschema. It opens the [practice series](../site/examples/night.zip) in a temporary directory, runs the five-exposure stack, checks the output counts and exercises both detail methods. It compares all input file hashes after processing. See [stack](stack.md) and [restore](restore.md) for the numerical choices and output HDUs.

## Detect loss of detail at zoom

Run the [canvas test](../scripts/view-pixels.cjs) with Node, Playwright Core and a local Chromium executable. Set `WKEXE` to the matching Playwright WebKit launcher to exercise that engine too.

```sh
ASTROCRAB="$bin" WORK="$HOME/.cache/astrocrab-check" \
PLAYWRIGHT_CORE=/path/to/node_modules/playwright-core \
CHROME=/path/to/chromium WKEXE=/path/to/pw_run.sh \
node scripts/view-pixels.cjs
```

The test writes a 4099 × 4101 pattern in FITS byte order with values that vary along both axes. It sets fixed linear limits and a non-integer centre at the junction of four tiles. It computes the expected value at every physical pixel centre directly from the requested FITS coordinates. A shifted row, a flipped axis, a reduced tile left on screen or a resampling seam must fail even when the displayed zoom label is correct.

The 0.7.1-dev run on Linux found zero differing pixels in each 740 × 544 rectangle. It covered Chromium and WebKit, zoom 1 and 3.65, at device scales 1 and 2. A separate native check used X11 with software OpenGL, compared 740 × 540 display pixels at both zooms and screen scales, and found zero differences. WebKit on Linux leaves Safari and the macOS compositor untested.

The [interaction checks](../scripts/view-browser-check.cjs) cover keyboard, touch, click coordinates and the transition from overview to original tiles. The [desktop checks](view-native.md) also cover moving between a filtered image and the source. Confirm that the same FITS pixel remains selected when toggling HDUs on a file without WCS.

## Check the processing

* Synthetic tests use known fractional translations, a missing sample, a bright outlier and repeated patterns. A supported fit recovers the offset. An ambiguous fit stops. Pixels outside the input never wrap around.
* The coverage HDU counts contributing samples after rejection. A missing output can have a nonzero count below the requested minimum.
* Constant fields remain constant around masks and edges. A simulated point source tests narrowing, position and integrated signal. The cropped result is checked against the same region of a full-frame run. The unfiltered extension retains the input's float32 samples.
* On three real 4096 × 4112 exposures, an independent whole-pixel registration and mean matched all 1,104,271 pixels of a fully covered 511 × 2161 region. Both filtered products retained this exact pre-filter region in HDU 1. One-thread and four-thread results agreed. Six separate region requests per filter differed from the corresponding full result by at most 0.000031 image units on a background near 498.

The real exposures are outside the repository. The synthetic checks are repeatable with the files in this checkout. A reduction in background noise or the apparent width of an edge alone does not establish improved angular resolution.

## Time equivalent operations

The [timing script](../scripts/bench-imaging.py) needs Linux, NumPy, Astropy, `astarithmetic` and `astconvolve`. Use a CPU in the current affinity mask, three finite primary images with the same dimensions, exposure, band and units, and a finite 2D image for the filter. Choose an existing scratch directory.

```sh
python3 scripts/bench-imaging.py --astrocrab "$bin" --cpu 0 --scratch "$HOME/.cache/astrocrab-check" \
  --rounds 20 --frames a.fits b.fits c.fits --detail crop.fits
```

One Linux run compared Astrocrab 0.7.1-dev with Gnuastro 0.23 on one logical CPU and one thread per program. Each trial includes process startup, reads and writes. The script warms up once, alternates the order, checks results on the warm-up and final runs, and records the full time series. The machine was shared. Values are milliseconds.

| Operation | Astrocrab median | Gnuastro median | Astrocrab p95 | Gnuastro p95 |
| --- | ---: | ---: | ---: | ---: |
| Mean and exposure count, three 4096 × 4112 frames on a common grid | 363.12 | 631.06 | 544.15 | 1004.55 |
| Unsharp mask, 511 × 2161, spatial Gaussian 41 × 41 | 67.02 | 5999.60 | 78.81 | 6371.12 |

With 20 repetitions, NumPy's higher percentile rule selects the maximum for p95. Use more repetitions to estimate tail latency. The count maps and means agreed exactly. For sharpening, both runs used FWHM 10, strength 0.75, matching edge handling and zero damping. The largest difference was 0.001953 image units, under four parts in ten million of the peak. The Gnuastro command uses spatial convolution followed by arithmetic. The numbers cover only these two command sequences. Registration, FFT convolution, PSF estimation and Richardson–Lucy are outside this comparison.
