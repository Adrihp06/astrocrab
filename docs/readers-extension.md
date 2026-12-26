# FITS readers: extension of the comparison

Complements [`readers.md`](readers.md) with a conformance sweep, an integrity cross-check, three more timing cases and one real image.
Small data files: [`readers-data/extension/`](readers-data/extension). Nothing in the product was changed.

## Setup

* Four configurations, one thread each: `crabfits` (this repository, one-thread API), CFITSIO C 4.6.2 (`-O3`), `fits-well` 0.5.0
  and Gnuastro 0.23 (`gal_fits_img_read_to_type`, a CFITSIO wrapper).
* Timings pinned to one logical CPU, warm page cache, 24 interleaved samples per reader and case (3 rounds of 8, 2 warm-up), median, p95 and MAD.
  Peak RSS comes from a separate process that reads once (base = header only). Process wall times: 15 rounds.
  Every reader's output was compared with an independent parser's values in a separate run, so validation is outside the times and the RSS.
* **Caveats.** The machine was shared with other jobs (load average 7-10 during the timings, shown per row in the CSV files). Pinned CPUs share cores with their SMT sibling:
  a short integrity run on the sibling CPU overlapped the u16 Rice timings; interleaving spreads that effect over all readers, but absolute times are only comparable inside a case.
  Differences under 5 % or 2 MAD are ties.
* **Inputs.** The conformance, u16 Rice, HCOMPRESS and 8192² files are synthetic and generated deterministically with `helpers/` helpers (SHA-256 in `SHA256_inputs.txt`).
  The real image is a WISE W2 Level 1b frame (`02659r140-w2-int-1b`, 1016² float32), from the NASA/IPAC Infrared Science Archive (IRSA).

## Conformance: 51 generated cases

46 cases must return pixels (all images) and 5 must be rejected (4 truncated files and one HDU without data). Whole image to float32; the central crop gives the same counts.
Capability is kept apart from precision: "error" and "unsupported" are not counted as inexact.

| Reader | Exact | Exact but sign of zero differs | Close (<= 2^-22 of the range) | Different | Error / unsupported | Expected rejections |
|---|---|---|---|---|---|---|
| `crabfits` | 43 | 2 | 0 | 1* | 0 | 5 of 5 |
| CFITSIO C | 43 | 0 | 0 | 2 (1*, inf read as NaN) | 1 (double outside float32 range) | 5 of 5 |
| `fits-well` | 41 | 2 | 1 (BSCALE cancellation, 1 pixel) | 1* | 1 (no `.fits.gz`) | 4 of 5 (the fifth is the truncated `.gz`, unsupported) |
| Gnuastro 0.23 | 41 | 0 | 0 | 4 (1*, and 3 with NaN where the file has numbers or inf read as NaN) | 1 (uint64 BZERO) | 5 of 5 |

\* The same case, GZIP_2 float with inf, disagrees with the generator's reference for **all four** readers, which agree with each other and with CFITSIO's `funpack`.
It is not attributed to any reader without further proof (fpack may store NaN where the source had inf); it is the only "different" for `crabfits`.
Each row sums to 46. In float64 the same readers agree on most cases; two quantised-Rice float cases differ from the reference identically in `crabfits` and CFITSIO (not investigated).
Data: `conformance.csv` (per case, reader, operation and type), `conformance_summary.csv`.

## Integrity: DATASUM / CHECKSUM, 40 verdicts

20 tile-compressed files written by `fpack` (which writes both sums), as written and with one byte flipped in the middle of the file.
`crabfits` (`Fits::check`), CFITSIO (`fits_verify_chksum`) and `astfits --verify` (Gnuastro 0.23) agree on all 40: 20 of 20 intact files verify, and 20 of 20 damaged files are detected by CHECKSUM
(DATASUM alone detects 16 of 20; the other 4 are flagged by CHECKSUM only; the three tools give the same verdict each time). The truncated file errors in all three and is not counted. Data: `integrity.csv`.

## Timings (one CPU, one thread, median ms, p95 in brackets, peak RSS in MiB; all pixel-exact)

| Case | `crabfits` | CFITSIO C | `fits-well` | Gnuastro | Load |
|---|---|---|---|---|---|
| u16 Rice, 4096² | 65.2 (71.9), 68.4 | 108.7 (125.9), 68.2 | 147.8 (153.5), 87.1 | 124.3 (159.5), 110.3 | 9.6 |
| int16 HCOMPRESS, 4096² | 157.8 (181.6), 68.4 | 409.8 (426.8), 70.2 | 267.1 (296.6), 86.9 | 441.6 (469.8), 110.6 | 6.9 |
| int16 plain, 8192² | 54.5 (59.3), 259.4 | 59.8 (63.0), 259.9 | 56.5 (63.9), 260.1 | 106.9 (117.1), 398.2 | 9.0 |
| WISE W2 1016² float32, whole image | 0.93 (1.26), 7.4 | 1.71 (2.68), 7.9 | 0.96 (2.47), 8.2 | 1.68 (1.81), 19.1 | 8.5 |
| WISE, central 256x256 | 0.30 (0.39) | 0.41 (0.52) | 0.38 (0.48) | 1.70 (1.80)** | 8.5 |

\** Gnuastro's call reads the whole image and the harness cuts the crop, so it is not a sub-region read.

Reading: on tile compression `crabfits` is 1.7 times (Rice) and 2.6 times (HCOMPRESS) faster than CFITSIO; on 8192² plain 16-bit the three are within 10 % (a tie by the 5 % rule only between `crabfits` and `fits-well`);
on the WISE image `crabfits` and `fits-well` tie for the whole image. PLIO at 4096² was not run: PLIO needs non-negative integers below 2^24 and the generated image has negatives (PLIO is covered by one small conformance case, exact in all four readers).
Data: `full_*.csv`, `center_wise.csv`, `memory_*.csv` and the `*_samples.csv` files with every repetition.

## Whole processes (WISE, not the `astrocrab` command)

Start-up plus open, read and exit of each harness binary, 15 rounds, median wall ms: `crabfits` 5.2, `fits-well` 5.8, CFITSIO 6.4, Gnuastro 16.8 (`process_wise.csv`).
These are the times of the benchmark programs, **not** of a complete `astrocrab` command, which also does other work.

## Limits

Single machine, shared and loaded; 24 samples; synthetic inputs except one real image; only four configurations; no NASA samples, tables, cubes or random groups here; the partial results for other readers are in `readers.md`.
