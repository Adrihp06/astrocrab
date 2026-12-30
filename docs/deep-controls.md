# Checks for joint diffuse searches

## Protocol

Run `scripts/science/deep_series.py` from the repository root with a release binary, NumPy, SciPy and Astropy. Indices 0 through 23 are for development. The validation run uses indices 24 through 47 and the same simulator, thresholds and instrumentation. It tests a different draw of noise and orientations. This is a local regression check. It measures neither accuracy on a particular instrument nor catalogue completeness.

```sh
mkdir -p "$HOME/.cache/astrocrab-check"
cargo build --locked --release
python scripts/science/deep_series.py target/release/astrocrab \
  --scratch "$HOME/.cache/astrocrab-check" --start 24 --rounds 24 --validate
```

Each field uses four 384 × 384 linear images offset by known subpixel translations. The artificial TAN coordinates cross RA zero. The first frame supplies the comparison grid. Pixel scale is 0.7 arcsec and the synthetic zero point is 25 in the pixel units. Half the fields use spatially correlated noise and half use independent noise. A weak gradient is present throughout. The tests contain no external catalogue or archive data. The generator inserts the same signal into individual exposures on their own grids before running the actual CLI.

* Blank fields count all positive regions and ridge segments as false alarms. Divide each count by its own tested area. Count negative responses separately.
* There are nine Gaussian patches per field, in three width groups with standard deviations of 5, 8 and 10 pixels. The peaks are 0.2, 0.4 and 0.65 times the input noise. A recovery requires a positive footprint containing the injected centre, with a peak no farther than two Gaussian sigma from it.
* A separate run substitutes straight Gaussian ridges with longitudinal sigma 24 and transverse sigma 2.5 pixels at varying angles. A recovery needs a positive segment within 21 pixels of the centre and 15 degrees of the orientation, modulo 180 degrees. A segment cannot count twice.
* Another run adds a patch in only the first exposure. Compare an agreeing sign with the stricter split search. Exposure groups are disjoint but use a common grid, masks and selection position.
* For every blank field, reconstruct the complete 8 × 8 pixel boxes and check their depths, valid counts and WCS with NumPy and Astropy. Verify the input hashes and the identity of every saved combined image.

## Acceptance criteria

These regression limits were set after the development run, before scoring the validation indices. They are expressed in terms of these artificial fields. The joined analysis must improve total recoveries for each morphology relative to its first exposure.

| Statistic | Requirement |
| --- | --- |
| Combined patch recoveries in increasing peak order | At least 20%, 65%, 85% |
| Combined ridge recoveries in increasing peak order | Report the faintest bin, at least 35% and 75% in the others |
| Positive regions on blank images | At most 8 per million tested centres |
| Positive ridge segments on blank images | At most 3 per million tested centres |
| Patches passing the split test | At least 35% of all injected patches |
| Blank detections passing the split test, either sign | At most 3 in the 24 combined fields |
| One-frame controls | At least half visible in the sum, at most 10% passing the split test |
| Median limiting surface brightness | Increase by more than 0.40 mag/arcsec² |
| Maximum absolute error against aperture calculation | Below 0.001 mag/arcsec² |

## One-thread cost

`scripts/science/deep_timing.py` uses a different, single 768 × 768 image with 36 Gaussian patches, plus a matched empty image. Compile the release CLI and use GNU Astronomy Utilities 0.23 on Linux. Choose a CPU available to the process. The optional `--nc-config` names a directory containing `astnoisechisel.conf` and `gnuastro.conf`.

```sh
python scripts/science/deep_timing.py target/release/astrocrab \
  --scratch "$HOME/.cache/astrocrab-check" --cpu 8 --rounds 32
```

This measures whole processes, writing the FITS detection map and a compact sky estimate. Astrocrab also saves the report and estimates a multiscale sky. The programs use their own algorithms. In both outputs count positive 8-connected components of at least 12 pixels and test whether each injected centre lies inside a retained component. These outcomes use a different matching rule from the multi-image trial. Verify that every repeated mask within a method agrees byte for byte. Time two warm-ups separately, then 32 alternating pairs. Report the higher order statistic for p95 and the median of process RSS peaks. Do not extrapolate this comparison to frame registration, halo fitting, the oriented filter bank or the independent split test.

## Validation on held-out fields

Run with the 0.7.4 analysis. Each column of injected objects contains 72 trials. There are 216 injected patches and 216 injected ridges in separate fields. The split requirement applies to patches only.

| Search | 0.2 × noise | 0.4 × noise | 0.65 × noise | All | False positives per million tested centres |
| --- | ---: | ---: | ---: | ---: | ---: |
| Patches, first exposure | 5 | 29 | 60 | 94 | 2.00 |
| Patches, four exposures | 33 | 68 | 72 | 173 | 5.46 |
| Ridges, first exposure | 0 | 4 | 32 | 36 | 0.32 |
| Ridges, four exposures | 1 | 49 | 71 | 121 | 0.65 |

On the 24 blank fields, the first frames produced 7 positive and 15 negative regions in 3,501,600 tested centres. The sums gave 19 positive and 13 negative regions in 3,482,573. The stricter split check retained just one blank region of either sign and 120 of 216 injected patches. All 24 single-exposure artefacts appeared in the sum. A matching sign alone would have kept 14 of them. None passed the stricter check. The groups share the selection position, so this test cannot rule out a repeated instrumental pattern or an error in the common background.

The median limiting surface brightness in 8 × 8 pixel boxes changed from 25.036 to 25.798 mag/arcsec². All independent aperture checks agreed within 0.000002 mag/arcsec². These synthetic fields passed the criteria above. With only one faint ridge recovered out of 72, do not infer a useful limit for that morphology from the box depth. The individual measurements and acquisition settings are in the [series data](imaging-data/deep-series.json).

## Timing result

| One thread on CPU 8 | Median wall time | p95 | Median peak RSS | Centres inside, out of 36 | Blank regions |
| --- | ---: | ---: | ---: | ---: | ---: |
| Astrocrab 0.7.4 | 47.43 ms | 69.47 ms | 22.15 MiB | 22 | 1 |
| GNU NoiseChisel 0.23 | 491.00 ms | 604.53 ms | 39.98 MiB | 12 | 1 |

On this image the wall time ratio was 10.35. Machine load went from 16.4 to 14.5. See the [timing data](imaging-data/deep-timing.json) for all samples. The image size, noise, thresholds and matching rule matter. In the earlier [field controls](science-controls.md) the two programs recovered 263 and 281 of 648 injections respectively. Use both sets of controls when choosing a detection strategy.
