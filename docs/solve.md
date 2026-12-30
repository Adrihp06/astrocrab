# Solve a FITS field locally

Use this when an exposure has no sky coordinates or its stars land in the wrong places. Supply a star list for the field, a second image of the same sky with a trusted WCS, or local sky indexes. The local matcher needs no starting position, rotation or scale. It searches only the field you supply. A convincing match cannot establish that the reference itself is correct.

## Start with one exposure

For a local catalogue, use an unused output name and keep the JSON record alongside it.

```sh
astrocrab solve target.fits --catalogue atlas.csv --offline \
  --output solved.fits --report solution.json
astrocrab doctor solved.fits --catalogue atlas.csv
```

For a reference exposure, select the HDU and plane of each image separately. HDU numbers start at zero. Planes start at one with axis 3 varying fastest. Without a selection the first image with at least two axes and its first plane are used.

```sh
astrocrab solve offset.fits --part 0 --plane 1 \
  --reference reference.fits --reference-part 0 --reference-plane 1 \
  --output corrected.fits --threads 2 --offline --json
```

These routes work without any service. The command refuses existing files, including links. A failed match writes no solution. Keep the originals and examine the result before using it for astrometry. Rechecking the same stars with `doctor` is useful for detecting format or coordinate errors. For an independent check, use other measured stars, preferably across the corners too.

## Choose a reference

* Aim for at least 25 isolated stars distributed across the detector. A solution requires at least 12 unique associations, including at least three held out for validation. A field with 12 detections may have too few usable pairs after screening.
* Supply a local CSV with `ra,dec` in decimal ICRS degrees. Optional columns include `name,kind,mag,error_arcsec`. Set `kind` to `star` or `variable`. In an untyped CSV the caller is responsible for selecting stars. A single comparable magnitude band helps the matcher find bright patterns. Ordering by brightness is useful if no magnitudes are present.
* Local catalogue JSON uses the objects from `region --json`, an `annotate` report or the star sample written by `field --save-stars`. Use a star sample rather than combining multiple observations of the same star. A Gaia position with magnitude and reported uncertainty at most 0.2 arcsec can be used without a stellar classification. Extended objects and published position errors above one arcsecond are excluded. Reported reference uncertainties are recorded when available. They are not weights in the fit.
* For moving catalogue positions supply `ref_epoch` in Julian years, `pmra` including cos(dec), and `pmdec`, both in mas/year. A dated target permits linear propagation to its observation epoch. Without a usable date, rows with known motion are excluded. Rows lacking motion remain at their catalogue positions. No parallax or radial velocity correction is applied. Use an exposure date applicable to the selected plane. A cube with different observation times per plane needs a correctly dated extraction first.
* The reference FITS needs a supported, invertible equatorial WCS in degrees. Use ICRS or FK5 J2000. It can include supported forward SIP terms or TPV coefficients. Incomplete transforms, lookup distortions and coupled spatial axes are unsafe. Motion between two FITS images is unknown. A copied or transformed version of the target can check coordinate transfer but cannot establish absolute accuracy.

Use images at least 32 pixels on each spatial axis and at most 64,000,000 pixels in each selected plane. Supply at most 4,096 usable reference positions within six degrees of the field centre and a catalogue no larger than 32 MiB. Crop an all-sky catalogue first. The solver targets near-square pixels and modest optical distortion.

## Combine reference exposures

If one reference only overlaps a corner of the target, add other exposures that cover the missing area. The [practice set](../site/examples/field.zip) contains two overlapping halves.

```sh
astrocrab solve target.fits --reference left.fits --reference right.fits \
  --output combined.fits --report combined.json
astrocrab field combined.fits --solution combined.json --catalogue atlas.csv \
  --report checked.json --csv checked.csv
```

Repeat `--reference` for up to eight distinct FITS files. All must use the same coordinate system, either ICRS or FK5 J2000. The reference HDU and plane selectors apply to every reference. All exposures must be connected by overlaps of at least three common positions per link. Each must contribute at least three fitted stars. The combined sample must have 12 to 4096 usable positions.

A shared position counts once. The matching radius is one pixel at the finest reference scale, capped at three arcseconds. The solver averages unit vectors when all members are mutually close and each belongs to a different exposure. It excludes chains of close neighbours and groups with two detections in the same frame. Check for blends, variability and motion between exposures, especially with very different pixel scales. `reference.frames` identifies each image by digest and reports its contribution. `matches[].reference_members` retains the input pixel and sky position of each contributing detection.

This is a coordinate transfer. The pixels of the target are never stacked or interpolated. A common error in all reference headers can survive validation. Supply a separate catalogue for the [additional check](field.md#check-the-plate-against-catalogues).

## Compressed exposures

The same command accepts ordinary FITS, whole-file gzip (including multiple members) and supported tile-compressed images. Use the actual image HDU, often 1 in an archive with an empty primary HDU. A science cube can have different tiling from its reference.

```sh
astrocrab solve science.fits.fz --part 1 --plane 2 \
  --reference atlas.fits.gz --offline --output plane2.fits --report plane2.json
```

* For a tiled science image use matching-width 8-, 16- or 32-bit integer Rice, or unquantized `GZIP_1`, `GZIP_2` or `NOCOMPRESS` tiles. Gzip and uncompressed tiles can hold FITS integers through 64 bits or 32- and 64-bit floats. The output is a plain FITS image with the original logical `BITPIX`, sample bits, scaling and integer null code. A constant integer `ZBLANK` becomes `BLANK`. Floating-point NaNs and signed zero keep their bit patterns.
* Quantized tiles, HCOMPRESS, PLIO, per-tile null codes, separate pixel masks and ambiguous scaling conventions are outside the science export subset. Keep the original unquantized exposure whenever possible. If only a lossy file survives, explicitly export the decoded plane to a separate FITS file with a trusted reader, verify units, missing pixels, calibration and date, and record the earlier loss. Decompression cannot recover discarded information. Additional encodings readable by crabfits may serve as a WCS reference. Check the report for a warning about centroid bias.
* The `input.storage` and FITS `reference.storage` objects record the outer gzip flag, tile codec, logical bit depth and whether the encoding supports exact export. SHA-256 values identify the files supplied to the command, including compression. Only the chosen plane is exported. Recompressing a file changes its identity.
* Each gzip file expands into a private temporary directory with a 768 MiB limit on the complete expanded file. Both files can coexist there. Every gzip member must pass its trailer checks. For larger gzip archives, decompress separately or extract the relevant HDU. Tiles may hold at most 4,194,304 samples across all axes.
* The plane limit is a size check, not a memory guarantee. At 64 million pixels a detection buffer needs 256 MB, with a possible second copy for masking. Detection workspaces and source lists need extra memory. Detection finishes before the output is assembled. A 64-bit output needs 512 MB plus header, padding and temporary decoding buffers. Leave room for the viewer and any memory-backed temporary files too.

## Find a field with local indexes

If you have the local `astrometry-engine` executable on PATH and [Astrometry.net index files](https://astrometry.net/doc/readme.html) covering the field and the relevant angular scales, you can start without a pointing. For a known field, a trimmed, dated catalogue usually makes the result easier to audit. This optional route never contacts an upload service or downloads indexes.

```sh
astrocrab solve target.fits --index-dir ./indexes --offline \
  --output indexed.fits --report indexed.json
astrocrab view target.fits --index-dir ./indexes --offline
```

Choose a folder containing the index FITS files directly. The scan looks for `AN_FILE` identifying a QUAD file in the first header block. In the native window you can also set `ASTROCRAB_INDEX_DIR` before opening a file. The optional executable must be discoverable in the environment of the running viewer.

Astrocrab sends only the image dimensions and ranked training centroids to a local process. Validation stars are withheld. The engine is allowed 90 seconds per search. Its `.rdls` table supplies reference positions. Astrocrab fits and tests a new WCS against these positions using the same acceptance tests as for a local list. The report hashes the ordered reference coordinates separately from the table bytes. With several index files the search is repeated in reverse order. A conflicting fit more than two pixels away at a tested star, or a failed repeat, stops the run. This check cannot prove the uniqueness of a position in the entire sky. Index positions are treated as ICRS with no proper-motion correction.

The offline control in `scripts/science/field_index.py` uses [locally built indexes](https://astrometry.net/doc/build-index.html) and an independent Astropy projection. It also checks empty and conflicting indexes. To reproduce it, make `build-astrometry-index` and `astrometry-engine` available and pass the program path and an unused working directory to the script.

## What was measured

The detector measures clean compact sources at signal to noise of at least six. It excludes strong elongation and all source flags except a strictly checked case of missing pixels in the wings. The brightest 512 eligible detections are considered. Every fourth detection in decreasing flux order is reserved before pattern matching.

If the only flag is `bad_pixels`, the solver checks the original samples in a circular region around the centroid. A complete core of radius at least two pixels and two Gaussian standard deviations is required. In a four-sigma radius, a connected cluster of three or more missing pixels or more than 15 percent missing area disqualifies the star. The scale comes from the larger of the measured source and stellar FWHM, with this check limited to Gaussian widths of 0.8 to 4 pixels. A Gaussian centred on the measured position must correlate at least 0.90 with the core and outperform models displaced 0.4 pixel in eight directions. This check is for positioning only. The original flux can still be biased. `input.checked_cores` and the same field on a FITS reference count eligible stars retained this way before the target limit.

1. Project the reference positions onto a gnomonic tangent plane using their mean sky direction. This handles fields across zero right ascension. Compare triangles of bright stars and local neighbours by side ratios. Test neighbourhoods of the brightest 84 training stars and then the full training list. Count each triangle once. This can both recover fainter common patterns and reveal a second plausible solution. Vote for scale, translation, rotation and parity. A target's prior WCS contributes no votes.
2. Refine the strongest transformations with one-to-one associations and an affine fit. Reject outliers and ambiguous neighbours. A materially different rival within 80 percent of the best residual-adjusted support causes rejection. The bounded pattern search can miss a solution, especially with few common bright stars or severe distortion.
3. Reproject around the fitted field centre. With at least 24 training matches covering 32 percent of the detector, compare quadratic and linear predictions in three folds of the training sample. A bounded quadratic must reduce prediction RMS by more than 30 percent and 0.05 pixel to produce TAN-SIP. Otherwise use TAN. Strong distortion may prevent a solution.
4. Require the convex hull of training stars to cover at least 18 percent of the detector for TAN or 32 percent for TAN-SIP, with support on both sides of both axes. Training RMS must be at most 0.5 pixel. The held-out check uses a 2.5-pixel association radius, independent reference assignments and no residual clipping. It tests the number, spread and residuals of the associations. Held-out RMS must be at most 0.65 pixel and no accepted validation offset may exceed 1.5 pixels. A uniform local density estimate checks for excessive accidental one-pixel alignments. It is a screening heuristic and gives no probability of a correct solution.

## Read the result

The new primary HDU holds one 2D plane. Its stored samples, integer scaling, blank codes and detector grid are copied without resampling. Selected exposure times, dates, filters, instrument information, gain, saturation, units and calibration metadata are retained when present. An extension with `INHERIT = F` uses only its own metadata. With `INHERIT = T` or no indicator, local values take precedence and missing observing metadata can come from the primary HDU. Long strings retain their `CONTINUE` cards. Headers for other planes, old coordinates and distortion coefficients, old checksums and unrelated HDUs are omitted. Retain the input for the full metadata and any associated weight or mask planes. The output includes input and reference SHA-256 values in HISTORY, validation count in `ACNVAL` and held-out radial RMS in arcseconds in `ACVRMS`.

`--report` writes the same `astrocrab.solve` version 1 record that `--json` prints. Inspect these fields together.

* `wcs` records the reference pixel and sky position, CD matrix in degrees per pixel, handedness as the determinant sign, and geometric mean scale in arcseconds per pixel. Optional `sip` rows give the x and y corrections in the order u², uv, v² about CRPIX.
* `quality.fit_rms_arcsec` (also `rms_arcsec`) describes stars used for fitting. `held_out_rms_arcsec` and `held_out_max_arcsec` describe the unused detections that received unique validation matches. Compare `held_out` with `held_out_candidates`. The latter includes unmatched detections. Pixel RMS uses the central scale.
* `coverage_fraction` is the area of the training hull divided by detector area. The WCS is extrapolated outside it. Each row of `matches` gives one-based target coordinates, reference coordinates, role and angular residual. Where a prior WCS was readable, `previous_residual_arcsec` compares that solution on the same pair.
* The held-out RMS estimates radial scatter relative to this reference on the matched sample. It cannot measure a common pointing error, catalogue bias, or the accuracy of unmatched stars. `absolute_error_arcsec` stays null.

## Carry the calibration into the field report

The solved FITS retains magnitude-system and exposure identifiers when supplied. Check its zero point, filter, instrument, time and exposure length before a [cross-exposure measurement](view.md#local-depth-and-evidence). Solving the plate provides sky coordinates. It cannot determine a photometric zero point.

Use the paired JSON with the resulting FITS. The report key `quality.footprint_pixels` traces the hull of the stars used to fit the plate. A point outside the hull relies on extrapolation even when it lies inside the detector.

```sh
astrocrab field solved.fits --solution solution.json --catalogue atlas.csv \
  --offline --report field.json --csv pairs.csv
astrocrab view solved.fits --field-report field.json --offline
```

The [field report](field.md) checks the selected plane and its SHA-256 digest, the FITS calibration cards, reference identity and residuals. The **Astrometry** tab distinguishes training and check stars. A match outside the supported area has no normalized separation based on the interior error estimate. The angular offset remains available.

## Reproduce the checks

From a checkout with the Rust dependencies cached, run `cargo test --offline --locked --lib solve::` and `cargo test --offline --locked --test solve`. For an independent WCS readback, build with `cargo build --offline --locked` and run `python3 scripts/check-solve-local.py target/debug/astrocrab` with NumPy and Astropy installed. This checks both handedness signs, a field crossing zero right ascension, displaced catalogue rows, quadratic distortion, exact cube samples and an unrelated field. The rotated COSMOS control uses the same observed pixels on both sides, so it only tests transfer and coordinate conventions.

Run `python3 scripts/check-solve-compressed.py target/debug/astrocrab` for independent Astropy checks of a scaled Rice cube, nested gzip and tile compression, unsigned integers, precision, nulls and scientific refusals. The comparison uses both unscaled sample bytes and physical values. The large-plane boundary test checks the arithmetic without allocating a 64-million-pixel image.

### Different exposures of the same sky

The offline [WISE experiment](../scripts/science/solve_wise.py) uses the four W2 Level 1b intensity frames from the [128 Nemesis example](../scripts/moving_real_nemesis.py). Place the IRSA files in a local directory with their original names, e.g. `02659r140-w2-int-1b.fits`. Their identifiers are 02659r140, 02663r141, 02667r141 and 02671r140. Use NumPy, SciPy and Astropy. The script verifies their hashes, creates private test files under the supplied scratch directory and writes JSON to standard output.

```sh
python3 scripts/science/solve_wise.py target/debug/astrocrab "$WISE" "$SCRATCH"
```

All twelve ordered pairs were tried. Each target retained its samples, observation time, exposure and basic calibration but had no pointing, scale or distortion hints. Three solutions passed, including both directions of the middle pair. The remaining nine were refused for ambiguity, insufficient coverage or fit quality. A failure to find a unique plate can occur on overlapping sky. Many sources in these images contain missing pixels, and some pairs overlap mostly along one edge.

The original WCS uses SIN with fourth-order SIP. The middle pair recovered TAN with quadratic SIP. The other accepted fit used TAN alone. The comparisons below are radial RMS in arcseconds. The pixel scale is about 2.76″.

| Target | Reference | Fit stars / held out | Fit | Held out | Grid inside training hull | Grid outside |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 02663r141 | 02659r140 | 25 / 7 | 1.181 | 1.201 | 0.907 | 5.139 |
| 02663r141 | 02667r141 | 28 / 6 | 0.385 | 0.803 | 0.189 | 1.302 |
| 02667r141 | 02663r141 | 27 / 7 | 0.382 | 0.435 | 0.330 | 0.793 |

Astropy read the written plates and reproduced the angular residuals against the reference detections. The grid compares the new and original target coordinates at 41 × 41 points including the corners. In table order the training hulls cover 41, 46 and 41 percent of the images. Outside them the largest offsets reached 12.18″, 4.32″ and 2.77″. In the first pair the validation stars agree within about half a pixel RMS, yet a corner differs from the original solution by over four pixels. A small held-out RMS cannot guarantee equal accuracy in the corners.

For a separate comparison the script excludes detections within three pixels of any reported pair and selects reciprocal neighbours within one pixel using the original headers. It allows otherwise compact sources with `bad_pixels` here to sample the noisier population. For the first solution, 159 additional pairs gave 0.555″ RMS between the original frames and 1.300″ after solving one side. For the middle pair, 163 additional pairs gave 0.546″ RMS between the original frames and 0.579″ and 0.626″ after solving one side. Selection favours agreement with the originals. Neither the two headers nor these comparisons establish an absolute position error.

Each solved exposure then replaced its original in a separate four-frame `moving` run. The object near the tutorial positions of 128 Nemesis was outside the first training hull and inside the other two. It was absent from all fitting and validation pairs. All four pixel centroids, fluxes and UTC midpoints were unchanged. At the object's position the solved headers differed from the originals by 1.342″, 0.114″ and 0.326″. The original track rate was 16.292″/h. The replacements gave 16.249″/h, 16.291″/h and 16.299″/h in table order. The comparison with the tutorial remains positional because its observer is unspecified.

The test requires recovery in both directions for the two middle exposures. It checks every accepted pair for exact samples including missing values, preserved metadata, agreement between the reported and independently computed residuals, and recovery of the four-frame track. It requires subpixel RMS inside the training hull and on at least ten additional pairs, and a shift below one pixel at the moving object. These are regression checks on these four files. The solver has no access to the removed headers or the tutorial positions.

### Three overlapping WISE references per target

Repeat the [multi-image experiment](../scripts/science/solve_many_wise.py) with the same four frames. Use a fresh scratch directory.

```sh
python3 scripts/science/solve_many_wise.py target/debug/astrocrab "$WISE" "$SCRATCH"
```

For each target the test removes its astrometry, solves from the other three exposures, then uses Astropy to compare the new plate with the hidden target header. All four targets passed as TAN with quadratic SIP. Each yielded identical solution files on a repeat run. The four targets share a field, instrument and observation sequence. The measurements describe this sequence only.

| Target | Fit / held out | Held-out RMS (″) | Grid RMS inside (″) | Largest grid difference outside (″) |
| --- | ---: | ---: | ---: | ---: |
| 02659r140 | 50 / 13 | 0.754 | 0.260 | 2.301 |
| 02663r141 | 66 / 17 | 0.498 | 0.352 | 1.192 |
| 02667r141 | 50 / 17 | 0.703 | 0.256 | 3.035 |
| 02671r140 | 58 / 23 | 0.722 | 0.244 | 2.198 |

The solver refused duplicate bytes, an unsupported FK5 equinox and a single reference shifted by three degrees in right ascension. When all three reference headers were shifted together, the first fit still gave 0.754″ held-out RMS. The hidden header revealed a 9972″ RMS discrepancy within the fit area. Even a coherent solution can point at the wrong part of the sky. Check a separate catalogue or a known sky position before trusting an absolute identification.
