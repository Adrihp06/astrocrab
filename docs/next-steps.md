# Work after Astrocrab 0.6.3

This was the plan after 0.6.3. Stages 0.6.4 through 0.6.9 were local development milestones. They ship together in [0.7.0](manual/release-notes.md). See the [viewer tests](series.md), [field controls](science-controls.md) and [measured limits](science-validation.md).

## 0.6.4 · FITS reading and stability

Use the public v0.6.3 tree as the control. Measure one logical CPU and one reader thread. Compare the same physical pixels and the same work in alternating order. Keep the first read in a process separate from subsequent reads. Include a plain 4096 × 4096 integer image, a float image with missing values, integer scaling and blanks, Rice and gzip, partial regions and a real observation. Cover HCOMPRESS and a higher thread count as controls. Record p50, p95, peak resident memory, faults and load. A shortcut that changes the output, skips validation or trades away a supported platform is ineligible.

| 4096 × 4096 to physical float32 | Aspirational median, ms |
| --- | ---: |
| INT16 | < 10 |
| FLOAT32 | < 15 |
| INT16 with unsigned offset | < 13 |
| Rice, one row per tile | < 50 |
| Rice, 128 × 128 tiles | < 55 |
| External gzip, INT16 | < 110 |

Measure the cost of a new output vector separately from buffer reuse. Check complete commands as well as library calls. Keep wins that repeat across independent blocks and document goals that remain open. No wall-clock assertions in CI. Check output against an independent reader, including orientation, saturation, nulls and edges of odd tiles. Run the existing suite, formatting and Clippy on the integrated tree.

The [development study](reader-latency.md) records the first results, the [reader checks](reader-latency.md#regions-and-precision) and the [time to a usable desktop window](reader-latency.md#desktop-window). The remaining reader work is the upper tail on uncompressed images, especially large INT16 allocations. An independent run on a second CPU architecture would also test the portable path and the influence of the host memory allocator.

## Later milestones

| Stage | Observer task | Evidence for review |
| --- | --- | --- |
| 0.6.5 | Inspect a folder of FITS frames. Choose a part and plane, adjust contrast, blink aligned epochs, inspect catalogues, measure separations, save a session and export selections. | Reopen a session and recover the same sky positions after pan, zoom and switching frames. Reject stale associations. Verify keyboard interaction, zero network traffic by default and unchanged original files. Measure first paint, pointer lag and peak memory on large fields. |
| 0.6.6 | Investigate unexplained detections across independent exposures. Keep coverage, repeated measurements, motion and image defects separate. | Blind tests with injected sources, empty fields, cosmic rays, fixed pixels, movers and missing services. Include repeated files and shared exposures. Report recovery and false candidates per field. Never infer discovery from catalogue absence. |
| 0.6.7 | Improve astrometry, difference imaging and photometry. Account for epoch, changing stellar profiles and local background. | Test known time series and held-out exposures from several instruments. Report bias, scatter, uncertainty coverage, edge effects and cases where the observations do not support calibration. |
| 0.6.8 | Search for extended, low surface brightness light on several spatial scales. | Inject galaxies, halos and streams at different angular sizes and brightnesses into real backgrounds. Measure false positives per area, completeness, lost flux and runtime at matched operating points against a documented NoiseChisel workflow. |
| 0.6.9 | Check the above on unseen fields, including faint hosts, crowded fields and failed catalogues. | Freeze parameters before opening the test sample. Include ambiguous and unassessed cases, separate rates from confidence intervals and reproduce the results from saved inputs. |
| 0.7.0 | Prepare an integrated community release. | Check the supported desktop and server packages, quick start, English manual and research examples against the same build. Confirm distribution and external services separately before publication. |
