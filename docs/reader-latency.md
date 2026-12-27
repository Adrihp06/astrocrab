# FITS reading after 0.6.3

This study compares the published `v0.6.3` source with the development reader. It measures the cost of opening an image, reading physical values into a new contiguous float32 array and closing the input. [Complete programs](#commands) and [other libraries](#other-libraries) have separate measurements.

The largest gains were in compressed images. On the 4096 × 4096 INT16 image in external gzip, the median fell from 121.73 to 78.88 ms and the 95th percentile from 150.40 to 100.96 ms. On the same array stored as plain INT16 the median stayed near 13.4 ms. Its p95 went up by 0.65 ms.

## One thread on one logical CPU

Each timing column is in milliseconds. “Peak” gives the median of six peak resident memory readings in MiB, each in a separate process reading the image once. The arrow goes from 0.6.3 to development. All synthetic fields have 4096 × 4096 pixels and a 64 MiB float32 output array.

| Input | Median, ms | p95, ms | Peak, MiB |
| --- | ---: | ---: | ---: |
| INT16 | 13.36 → 13.41 | 30.61 → 31.27 | 66.47 → 66.53 |
| FLOAT32 | 19.14 → 19.13 | 21.04 → 20.06 | 66.46 → 66.50 |
| Unsigned 16-bit via BZERO | 31.11 → 30.87 | 32.85 → 32.69 | 66.50 → 66.44 |
| INT16, BSCALE, BZERO and BLANK | 18.37 → 15.90 | 19.30 → 16.36 | 66.52 → 66.53 |
| Rice, INT16 rows | 64.65 → 50.02 | 81.94 → 62.34 | 67.47 → 67.42 |
| Rice, INT16, 128 × 128 tiles | 74.62 → 55.23 | 94.11 → 65.86 | 67.43 → 67.38 |
| Rice, unsigned 16-bit | 57.47 → 38.37 | 73.06 → 53.94 | 67.42 → 67.46 |
| Rice, quantized FLOAT32 | 55.80 → 36.65 | 57.00 → 37.79 | 67.05 → 67.10 |
| HCOMPRESS, INT16 | 184.52 → 160.87 | 201.63 → 175.82 | 67.50 → 67.38 |
| GZIP_1, INT16 | 134.21 → 96.17 | 147.57 → 110.21 | 67.77 → 67.79 |
| GZIP_2, lossless FLOAT32 | 170.07 → 122.47 | 176.45 → 126.62 | 69.32 → 69.46 |
| External gzip, INT16 | 121.73 → 78.88 | 150.40 → 100.96 | 98.59 → 98.73 |
| WISE W2, original | 1.064 → 1.067 | 2.629 → 2.593 | 6.62 → 6.63 |
| WISE W2, external gzip | 15.47 → 11.82 | 17.73 → 14.96 | 10.51 → 10.58 |
| Legacy Surveys, original | 0.196 → 0.196 | 0.223 → 0.220 | 2.73 → 2.79 |
| Legacy Surveys, external gzip | 0.993 → 0.835 | 1.178 → 0.906 | 3.02 → 3.26 |

Eleven cases improved by over 5% on both timing measures. Each of these cases had a lower median in all twelve blocks. The remaining five had median differences below 1%. Peak RSS changed by at most 0.24 MiB. The [median goals](next-steps.md) are deliberately strict. External gzip met its target. The two INT16 Rice cases missed by 0.02 and 0.23 ms in this run. They crossed those targets in an earlier run on the same host. Plain INT16, FLOAT32 and offset INT16 remain above target. None of the thresholds is a CI assertion.

To check whether a single unusual round explained the result, we recalculated the medians and p95s twelve times per input, each time omitting one entire matched block. All eleven improvements stayed above 12% on both measures in every repetition. The plain INT16 p95 remained **higher**, by 1.23% to 5.59%. These [ranges](reader-latency-data/sensitivity.csv) describe sensitivity to the recorded rounds. They do not predict the range on a different host.

### Why some plain reads take longer

A newly allocated array may pay for many more memory pages on its first write. The [fault counts](reader-latency-data/faults.csv) describe this association. Linux transparent huge pages were enabled. A fault count alone does not establish a page size or the cause of an individual delay.

For example, 196 of 240 development INT16 reads incurred fewer than 1,536 minor faults. Their median was 13.18 ms. The 18 reads with at least 15,000 minor faults had a median of 30.94 ms. The total p95 above includes **all** reads. For INT16 Rice rows, even the high-fault group improved from 72.61 to 54.06 ms. Where an application already has a buffer of the right size, `Image::read_into` lets it avoid reserving a new one for each frame. The table below uses that separate `into` mode with 128 subsequent reads per build. The first call allocates the buffer. This option was already available in 0.6.3, so the lower INT16 time here does not count towards the fresh-allocation goal.

| Reused buffer | Median, ms | p95, ms |
| --- | ---: | ---: |
| INT16 | 9.62 → 9.63 | 10.05 → 10.19 |
| FLOAT32 | 14.24 → 14.40 | 14.82 → 15.39 |
| Unsigned 16-bit via BZERO | 9.82 → 9.72 | 11.69 → 11.02 |
| Rice, INT16 rows | 49.20 → 31.56 | 49.80 → 32.05 |

### Regions and precision

With a 256 × 256 centre crop the WISE median went from 0.290 to 0.166 ms. INT16 Rice with 128 × 128 tiles went from 0.347 to 0.177 ms. External gzip still requires decoding the whole stream and is excluded from that crop series.

Both versions produced identical float32 bits for the [16 whole images and 16 crops](reader-latency-data/pixels.csv). Each verification pass covered 204,570,752 output positions, including 116,864 nulls. These totals count repeated images, compressed representations and crops. We repeated the checks at one and four CPUs. For plain and externally compressed inputs a Python reader calculated physical values. The tiled reference was Python fitsio backed by CFITSIO. Across implementations, signed zeros must match and two NaNs both represent missing data. For lossy compression the reference is the restored image.

A separate [edge and plane test](reader-latency-data/edges.csv) compared 345 requests against CFITSIO. They cover 15 inputs including odd tile sizes, unsigned integers, blank pixels, quantized floats, a PLIO mask, concatenated gzip members and four-plane cubes. All 9,548,226 returned values agreed at both CPU settings. The cube requests include partial and complete sets of planes.

### Four-CPU check

In the first four-core test, 72 subsequent reads per build showed a higher p95 on plain INT16 (+12.86%) and FLOAT32 (+10.36%). We repeated those two inputs and unsigned INT16 with a longer run. Each variant contributed 480 subsequent reads per image in 24 blocks. The larger differences did not persist. Both runs are in the data, with the longer run under `repeat`. The [block checks](reader-latency-data/repeat.csv) cover the longer run.

| Input | Median, ms | p95, ms |
| --- | ---: | ---: |
| INT16 | 10.09 → 10.10 | 13.06 → 12.88 |
| FLOAT32 | 12.01 → 11.99 | 15.59 → 15.47 |
| Unsigned 16-bit via BZERO | 12.71 → 12.72 | 18.16 → 18.17 |

## Changes under test

* Rice decoding processes groups of small codes, falling back to individual codes when the input word has too few bits. The final partial word handles a 64-bit boundary without shifting by 64. HCOMPRESS reads dense sign and coefficient groups together.
* On supported x86-64 CPUs, [multiversion](https://docs.rs/multiversion/0.9.2/multiversion/attr.multiversion.html) selects LZCNT for Rice and AVX2 for scaled 16-bit and quantized samples. The portable Rust code is available with `--no-default-features` in the library.
* [Sirocco](https://docs.rs/sirocco/0.4.2/sirocco/) decodes gzip tiles into reusable storage. For files and pipes the decoder checks each member and only initializes another 128 KiB of output when needed. A first experiment doubling the initialized area raised peak memory on the large external gzip case by about 32 MiB. The final approach avoids that extra resident copy.
* Crops convert only the requested sample span. Dither state advances over skipped pixels. Narrow integer requests no longer fail because of a blank or a large value outside the crop. Lossless GZIP_2 floats can be read straight from the four byte planes.
* Commands share the open input for headers and pixel reads. The detector copies a retained frame only when it has to mask invalid margins. The native window can show a sampled field during measurement. Both viewers accept one annotation at a time and lay out labels at the current zoom. The window reuses the image checksum from annotation for queries and saved selections. Standalone pages without saved reports skip that checksum. The HTML path streams its result to a temporary file before replacing the output. The display curve evaluates its fixed white level once per image.

## Measurement protocol

The host ran Linux x86-64 on a Ryzen 7 7735U with 8 physical cores and 16 logical CPUs. Rust 1.100.0 compiled both readers with the same release profile. The main run used logical CPU 8 and one reader thread. Its SMT sibling, CPU 9, was available to other users. Load averages sampled during the main run ranged from 2.40 to 6.45. No memory or CPU settings were changed on the host.

Before timing, the driver reads each input to check its SHA-256, warming the OS page cache. Each of 12 blocks uses four processes, alternating ABBA and BAAB. Each process reads 11 times. The [timing data](reader-latency-data/timings.csv) keep 24 first reads per variant apart from the 240 subsequent reads per variant in the headline table. Each previous result has gone out of scope before the next timer starts. A sampled sum after timing keeps the work observable. Full array comparisons run separately. The p95 is the inclusive linearly interpolated 95th percentile across readings. The data describe this host and this input set, with no claim about cold disks, other machines or every FITS reader.

| Series | Meaning |
| --- | --- |
| `full` | Primary one-CPU measurements. |
| `isolated` | One read per process, used for peak memory. Six samples are too few to estimate tail latency reliably. |
| `crops` | Centre 256 × 256, one CPU, ten blocks, nine reads per process. |
| `reuse` | Same output buffer within a process, one CPU, eight blocks, nine reads per process. |
| `four` | CPUs 0, 2, 4 and 6, six blocks, seven reads per process. |
| `repeat` | Three plain formats on the same four CPUs, 24 blocks, 11 reads per process. |
| `shared` | Both readers linked into one executable, selected by its name before timing. Each uses its own decoder. A control for the influence of binary layout. |

In the shared-executable control, the new reader again had lower median times on all four large compressed inputs, by 26.6% to 30.0%. Plain INT16 and FLOAT32 medians moved by less than 2%. Results in this control use separate processes and one executable containing both versions of the reader.

## Commands

The [command measurements](reader-latency-data/commands.csv) used one CPU and the same WISE exposure compressed with gzip. Each of 30 blocks launched four separate processes, alternating ABBA and BAAB. This gives 60 runs per version per command. The wall clock includes program startup, command execution and output to a pipe or an HTML file. The comparison of outputs took place after timing. The memory column is the median of the process peaks.

| Offline task | Median, ms | p95, ms | Peak, MiB |
| --- | ---: | ---: | ---: |
| `identify` at FITS (512, 512) | 45.73 → 31.18 | 48.80 → 35.54 | 16.21 → 15.99 |
| `doctor` | 83.00 → 66.65 | 98.64 → 79.98 | 19.84 → 16.19 |
| `annotate` to JSON | 96.99 → 83.09 | 102.71 → 90.62 | 30.70 → 29.88 |
| `view --no-open` to HTML | 176.79 → 111.75 | 187.40 → 116.77 | 43.51 → 23.90 |

The HTML matched byte for byte. The JSON checks omit the report generation time. The only intentional change to the checked results is the WISE date in [doctor](doctor.md) and its effect on the verdict. The four WISE headers contain UTC archive keywords for the exposure midpoint. They now give a warning (exit 2) in place of a missing-date failure (exit 4). Position lookups still require a suitable clock and observer. A separate check on all four original WISE exposures found identical measured motion and associations. On the pair used for the [128 Nemesis control](../scripts/compare_real_nemesis.py), the strongest positive was 0.27 arcsec from the reference position. Comparing one exposure to itself returned zero residuals and a warning.

## Desktop window

The [launch records](reader-latency-data/window.csv) compare release (A) and development (B) on Linux with software rendering. The first time is the first captured frame with a visible field. The ready time also requires the measured inspector. The preview has no active measurements. Times include launching the process, detecting the window and capturing the screen. They are upper bounds for visible paint. The memory column is the median of process peaks through startup, before zooming.

| Image | First field, ms | Ready, ms | Peak, MiB | Detections |
| --- | ---: | ---: | ---: | ---: |
| INT16 4096 × 4096 | 757.97 → 158.99 | 757.97 → 520.72 | 230.31 → 215.69 | 287 |
| FLOAT32 3900 × 3900 | 1763.28 → 144.26 | 1763.28 → 871.06 | 391.28 → 251.56 | 8704 |
| WISE W2 | 268.09 → 153.92 | 268.09 → 153.92 | 152.57 → 149.05 | 1162 |
| Legacy Surveys | 180.06 → 156.22 | 180.06 → 156.22 | 134.86 → 134.71 | 72 |

Each reader used one thread. The window, driver, worker and screenshot tool shared CPUs 0, 2, 4 and 6. The test used Xvfb at 1600 × 1000, a 1280 × 800 window and Mesa llvmpipe with two rendering threads. After a warm-up pair, five alternating ABBA and BAAB blocks gave ten launches per build and field. The one-minute load average ranged from 4.58 to 5.10. These are medians, with too few observations to estimate a reliable tail. Hardware acceleration and other operating systems remain untested.

The two large fields showed a preview during measurement. The 3900 × 3900 test field contains 9,000 synthetic stars and uses the same fixed seed as the browser checks. Both viewers counted the same detections on all four fields. In development the image retains its position between preview and inspection. The zoomed-out window averages display samples before upload. The original measurements and coordinate transform are independent of this step.

On both large images, five clicks per build at fit and 1:1 agreed with the expected coordinates within 0.01 pixel. Saved targets, sky positions where available and marks agreed with the release. In the 844 × 672 interior of the image area, the normal and inverted 1:1 screenshots were byte-identical across builds. The tests also used a local stand-in for a slow catalogue reply to check selection changes, cancellation and closing. The stand-in ran `identify --offline`. We checked that the saved selection and the clipboard retained explicit offline and thread options, then used the copied command to measure the same source. No live service latency is included.

## Other libraries

These are **separate trials** on the same host with the same one-CPU limit, page cache warm and a fresh physical float32 output for each read. Compare numbers across a single row. The harness, alternating order and memory conditions differ from the main A/B. For example, plain INT16 took 30.45 ms here and 13.41 ms in the main run. Neither table predicts a particular time on a user's machine.

Each entry gives a median in ms. The [full table](reader-latency-data/contrast.csv) includes p95, peak resident memory, host load and every exclusion. We ran six shuffled rounds of eight readings per configuration after two warm-ups per process. Memory is the median of three separate one-read process peaks including runtime and verification overhead. The load average ranged from 1.95 to 3.47. The builds were crabfits in development, fits-well 0.5.0, CFITSIO 4.6.2 and Gnuastro 0.23 from Debian, and Astropy 8.0.3 with NumPy 2.5.5. Gnuastro's image reader calls CFITSIO.

| Input | crabfits | fits-well | CFITSIO | Gnuastro | Astropy, mmap | Astropy, no mmap |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| INT16 | 30.45 | 31.10 | 36.38 | 56.17 | 72.79 | 136.04 |
| FLOAT32 | 34.77 | 34.93 | 48.53 | 48.04 | 73.65 | 184.91 |
| BZERO | 20.01 | 52.03 | 29.27 | 47.84 | — | 73.79 |
| BSCALE + BLANK | 30.16 | 64.53 | 38.15 | 36.72 | — | 145.17 |
| Rice INT16, rows | 53.03 | 114.94 | 116.04 | 133.38 | 238.62 | 245.95 |
| Rice INT16, 128 × 128 | 43.94 | 110.89 | 104.97 | 119.63 | 146.00 | 158.56 |
| Rice UINT16 | 42.96 | 143.18 | 108.30 | 124.29 | — | 216.51 |
| Rice FLOAT32, quantized | 53.97 | 123.38 | 119.95 | 124.32 | 224.23 | 239.12 |
| HCOMPRESS | 146.20 | 269.82 | 408.61 | 435.17 | 580.67 | 564.04 |
| GZIP_1 | 96.33 | 173.21 | 161.27 | 179.13 | 312.27 | 317.68 |
| GZIP_2 | 136.51 | 228.92 | 220.55 | 219.32 | 573.80 | 642.53 |
| External gzip | 97.28 | — | 151.43 | 173.75 | 363.53 | 360.99 |
| WISE W2 | 0.752 | 0.778 | 1.55 | 1.57 | 1.90 | 3.77 |

Across 13 files and six configurations, 74 produced the expected float32 array in the order checked. These yielded 3,552 timings. A dash means no comparable time. Explicit memory mapping in Astropy failed on the three inputs with scaling or null keywords. We measured Astropy's other mode for all three. The tested fits-well interface requires a separate inflater for external gzip. We omitted that configuration instead of pre-decoding its input.

Plain INT16, plain FLOAT32 and WISE W2 were within 4% of fits-well. The largest differences were in compressed images. On this set, crabfits took less time than Gnuastro in every row. The comparison covers reads through the named interfaces on Linux. It does not cover application startup, GUI tools, the underlying disk or other tasks such as reading catalogue tables.

## Reproduction

The [reproduction guide](../scripts/reader-ab/README.md) lists the inputs, dependencies and commands. The [manifest](reader-latency-data/run.json) contains the input and reader executable hashes for the main run. The real fields are a WISE W2 Level 1b exposure from [IRSA](../scripts/moving_real_nemesis.py) and the [Legacy Surveys example](site.md) in this repository. Only the original representations are survey products. The external gzip files were generated locally for the comparison.
