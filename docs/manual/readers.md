For the 0.7.0 changes, use the [one-thread comparison with 0.6.3](reader-latency.html). The tables below preserve the original comparison among readers and keep those measurements separate from the new ones.

This page compares how long different programs take to **read the pixels of one FITS image** into memory, and how much memory the read peaks at. It
is a technical sample, not a verdict. It says nothing about the speed of `detect`, of the viewer or of the desktop window, and it does not
name a best reader: where two results are within 10 % or within 2 MAD of each other, treat them as a tie. No claim is made about the median, the tail or the memory in general.

## What was measured

- **Task.** Open the file, read the whole image of the first HDU into a new array of 32-bit floats with physical values (BSCALE, BZERO and BLANK
  applied), close the file. Every reader that appears in a table did exactly this, and its output equalled an independent exact check (a separate
  parser in Python) before its time was accepted. A reader that is missing from a table was left out of that case for one of three reasons: it does not support the file kind, its output was different from the independent check, or
  the harness did not run it there. The full report says which. A missing row says nothing else about the reader.
- **Files.** Ten simulated images of 4096 × 4096 pixels, made by a deterministic script of the project, one per case below. They are fixed files, not
  random draws per run.
- **Timing.** 32 samples per reader and file, taken in interleaved rounds, one thread, one logical CPU (number 8 of an AMD Ryzen 7 7735U, governor
  powersave), warm page cache (the files are read before timing and the system cache is never dropped). The harnesses in Rust, C and Python kept the previous
  result alive while the next read ran. **Median** and **p95** are of those 32 times; **MAD** is the median absolute deviation.
- **Load.** The machine was busy: the one-minute load average at the runs ranged from 3.2 to 28.1. The numbers are comparable within a table, not
  across tables, other machines or other versions.
- **Memory.** Peak resident set size (RSS) of a separate process that does **one** read, median of 5, same CPU.
- **Versions.** Astrocrab reader (crabfits) at commit `7d67f8e`; fits-well 0.5.0, fitsio-pure 0.31.3, fitsrs 0.4.1; CFITSIO 4.6.2 built
  with `-O3` (static) and the Debian 4.6.2 package; Gnuastro 0.23 `gal_fits_img_read_to_type`; Astropy 8.0.3 with and without memmap (NumPy 2.5.5); fitsio 1.4.2 (Python);
  nom.tam.fits 1.23.1 on JDK 21; WCSTools 3.9.7; astrogo/fitsio 0.3.0 (Go); Python 3.14.5, rustc 1.100.0 (opt-level 3, thin LTO, no `target-cpu=native`), gcc 14.2.0 (`-O3`), Go 1.25.5; Linux 6.12.121, 19.8 GB of memory.
  The full record is [`docs/readers-data/environment.json`](https://github.com/Adrihp06/astrocrab/blob/v0.6.3/docs/readers-data/environment.json).

These are the consolidated results **before** the last adjustment of the series reader of Astrocrab. The separate A/B of that adjustment is below and is not mixed with these tables: here each read is one image.

## Results

Times are in milliseconds, memory in MiB, one table per file, readers sorted by median. The same 102 rows (one per reader and file, with the sample count and the load average) are in the
[downloadable CSV](../examples/readers/single-core-full-read.csv).

<!--TABLES-->
### 16-bit integer, uncompressed

File `s_i16_plain.fits`, 4096 × 4096 pixels. Sorted by median.

| Reader | Median ms | p95 ms | MAD ms | Peak RSS MiB |
|---|--:|--:|--:|--:|
| crabfits (Astrocrab), 1 thread | 13.47 | 14.41 | 0.32 | 67.5 |
| fits-well 0.5.0, 1 rayon thread | 13.63 | 15.77 | 0.29 | 68.2 |
| CFITSIO 4.6.2, C, -O3, static | 14.8 | 18.07 | 0.37 | 68 |
| Astropy 8.0.3, memmap | 15.32 | 16.7 | 0.27 | 147.2 |
| Astropy 8.0.3, no memmap | 19.82 | 21.97 | 0.78 | 147.3 |
| CFITSIO 4.6.2, C, Debian package | 20.13 | 22.03 | 0.53 | 74.7 |
| WCSTools (C) | 23.25 | 24.2 | 0.61 | 98 |
| Gnuastro 0.23, C library | 26.81 | 27.95 | 0.25 | 110.1 |
| fitsio-pure 0.31.3 (Rust) | 29.39 | 31.4 | 0.46 | 99 |
| fitsio 1.4.2 (Python, CFITSIO) | 33.3 | 34.74 | 0.45 | 132.5 |
| astrogo/fitsio (Go) | 45.73 | 49.02 | 0.66 | 132.6 |
| fitsrs 0.4.1 (Rust) | 142.73 | 145.54 | 0.48 | 67.1 |
| nom-tam-fits (Java) | 168.66 | 222.8 | 30.23 | 237.9 |

### 16-bit integer with BSCALE, BZERO and BLANK

File `s_i16_bscale_blank.fits`, 4096 × 4096 pixels. Sorted by median.

| Reader | Median ms | p95 ms | MAD ms | Peak RSS MiB |
|---|--:|--:|--:|--:|
| crabfits (Astrocrab), 1 thread | 21.02 | 45.76 | 0.78 | 67.5 |
| CFITSIO 4.6.2, C, -O3, static | 26.73 | 30.68 | 1.05 | 68 |
| CFITSIO 4.6.2, C, Debian package | 27.12 | 31.59 | 1.15 | 74.6 |
| Gnuastro 0.23, C library | 30.65 | 38.88 | 3.8 | 79 |
| fitsio-pure 0.31.3 (Rust) | 35.74 | 45.25 | 2.59 | 98.9 |
| Astropy 8.0.3, no memmap | 47.03 | 362.08 | 3.81 | 147.6 |
| fits-well 0.5.0, 1 rayon thread | 58.48 | 66.07 | 3.75 | 68.1 |
| nom-tam-fits (Java) | 481.21 | 614.52 | 63.78 | 236.1 |

### unsigned 16-bit (BZERO 32768)

File `s_u16_bzero.fits`, 4096 × 4096 pixels. Sorted by median.

| Reader | Median ms | p95 ms | MAD ms | Peak RSS MiB |
|---|--:|--:|--:|--:|
| crabfits (Astrocrab), 1 thread | 16.92 | 24.51 | 1.91 | 67.3 |
| CFITSIO 4.6.2, C, -O3, static | 22.42 | 41.23 | 2.88 | 67.9 |
| CFITSIO 4.6.2, C, Debian package | 26.88 | 45.77 | 3 | 74.7 |
| fitsio-pure 0.31.3 (Rust) | 31.72 | 36.22 | 1.17 | 99 |
| WCSTools (C) | 32.37 | 40.33 | 4.15 | 97.9 |
| Gnuastro 0.23, C library | 35.4 | 42.64 | 1.3 | 110 |
| Astropy 8.0.3, no memmap | 40.26 | 53.62 | 2.52 | 147.4 |
| fits-well 0.5.0, 1 rayon thread | 55.01 | 77.53 | 5.23 | 68.3 |
| fitsio 1.4.2 (Python, CFITSIO) | 66.98 | 110.31 | 8.18 | 132.5 |
| nom-tam-fits (Java) | 443.11 | 716.4 | 45.5 | 239 |

### 32-bit float, uncompressed

File `s_f32_plain.fits`, 4096 × 4096 pixels. Sorted by median.

| Reader | Median ms | p95 ms | MAD ms | Peak RSS MiB |
|---|--:|--:|--:|--:|
| crabfits (Astrocrab), 1 thread | 19.43 | 22.13 | 0.27 | 67.3 |
| Astropy 8.0.3, memmap | 20.15 | 21.09 | 0.24 | 179.2 |
| fits-well 0.5.0, 1 rayon thread | 20.24 | 23.49 | 0.48 | 68.2 |
| fitsio 1.4.2 (Python, CFITSIO) | 28.29 | 30.54 | 0.57 | 125.4 |
| Astropy 8.0.3, no memmap | 29.42 | 35.56 | 0.99 | 179.3 |
| CFITSIO 4.6.2, C, Debian package | 32.12 | 116.37 | 0.65 | 74.6 |
| CFITSIO 4.6.2, C, -O3, static | 32.13 | 36.23 | 1.52 | 68 |
| Gnuastro 0.23, C library | 32.89 | 97.2 | 1.84 | 79.3 |
| WCSTools (C) | 37.12 | 40.25 | 0.63 | 130 |
| fitsio-pure 0.31.3 (Rust) | 48.66 | 54.6 | 1.28 | 131 |
| astrogo/fitsio (Go) | 56.41 | 69.19 | 3.01 | 196.6 |
| fitsrs 0.4.1 (Rust) | 91.75 | 96.62 | 1.26 | 67 |
| nom-tam-fits (Java) | 135.21 | 225.17 | 27.49 | 189.7 |

### 16-bit integer, whole file gzip

File `s_i16_plain.fits.gz`, 4096 × 4096 pixels. Sorted by median.

| Reader | Median ms | p95 ms | MAD ms | Peak RSS MiB |
|---|--:|--:|--:|--:|
| crabfits (Astrocrab), 1 thread | 136.38 | 172.41 | 16.43 | 99.7 |
| CFITSIO 4.6.2, C, Debian package | 136.78 | 159.92 | 3.32 | 106.3 |
| CFITSIO 4.6.2, C, -O3, static | 139.02 | 179.4 | 13.52 | 99.9 |
| Gnuastro 0.23, C library | 148.28 | 159.93 | 5.2 | 110.1 |
| fitsio-pure 0.31.3 (Rust) | 150.76 | 177.98 | 8.61 | 104.9 |
| Astropy 8.0.3, no memmap | 285.64 | 371.95 | 18.8 | 148.1 |
| Astropy 8.0.3, memmap | 286.5 | 374.42 | 11.36 | 148.3 |
| nom-tam-fits (Java) | 366.72 | 588.84 | 55.62 | 239.2 |
| fitsio 1.4.2 (Python, CFITSIO) | 405.11 | 710.64 | 46.54 | 164.8 |

### 16-bit integer, tile-compressed Rice, row tiles

File `s_i16_rice_rows.fits.fz`, 4096 × 4096 pixels. Sorted by median.

| Reader | Median ms | p95 ms | MAD ms | Peak RSS MiB |
|---|--:|--:|--:|--:|
| crabfits (Astrocrab), 1 thread | 66.07 | 82.61 | 6.64 | 68.3 |
| CFITSIO 4.6.2, C, -O3, static | 104.31 | 125.21 | 6.36 | 68.1 |
| fits-well 0.5.0, 1 rayon thread | 113.69 | 154.12 | 12.53 | 87.1 |
| fitsio-pure 0.31.3 (Rust) | 123.28 | 175.05 | 15.01 | 83.1 |
| CFITSIO 4.6.2, C, Debian package | 123.81 | 146.38 | 10.92 | 74.9 |
| Gnuastro 0.23, C library | 135.15 | 199.43 | 16.98 | 110.3 |
| Astropy 8.0.3, memmap | 136.91 | 217.9 | 8.62 | 162.8 |
| Astropy 8.0.3, no memmap | 187.34 | 991.98 | 59.02 | 147.6 |
| fitsio 1.4.2 (Python, CFITSIO) | 333.07 | 1050.84 | 38.85 | 132.8 |
| nom-tam-fits (Java) | 393.67 | 558.82 | 49.42 | 265 |

### 16-bit integer, tile-compressed Rice, 128-pixel tiles

File `s_i16_rice_t128.fits.fz`, 4096 × 4096 pixels. Sorted by median.

| Reader | Median ms | p95 ms | MAD ms | Peak RSS MiB |
|---|--:|--:|--:|--:|
| crabfits (Astrocrab), 1 thread | 72.68 | 101.86 | 7.97 | 68.1 |
| CFITSIO 4.6.2, C, Debian package | 132.19 | 205.29 | 14.16 | 76.4 |
| CFITSIO 4.6.2, C, -O3, static | 146.39 | 169.07 | 13.83 | 70.1 |
| Gnuastro 0.23, C library | 146.92 | 169.79 | 14.88 | 110.3 |
| fitsio-pure 0.31.3 (Rust) | 147.54 | 184.47 | 16.21 | 82.4 |
| fits-well 0.5.0, 1 rayon thread | 151.34 | 204.69 | 26.24 | 87.3 |
| Astropy 8.0.3, memmap | 164.21 | 441.81 | 35.43 | 162.8 |
| Astropy 8.0.3, no memmap | 311.82 | 519.03 | 121.24 | 147.6 |
| nom-tam-fits (Java) | 370.21 | 579.58 | 35.82 | 304.6 |
| fitsio 1.4.2 (Python, CFITSIO) | 385.72 | 748.33 | 87.26 | 132.9 |

### 16-bit integer, tile-compressed GZIP 1

File `s_i16_gzip1.fits.fz`, 4096 × 4096 pixels. Sorted by median.

| Reader | Median ms | p95 ms | MAD ms | Peak RSS MiB |
|---|--:|--:|--:|--:|
| crabfits (Astrocrab), 1 thread | 186.98 | 222.56 | 16.37 | 68.8 |
| fits-well 0.5.0, 1 rayon thread | 224.8 | 447.53 | 26.8 | 92.2 |
| CFITSIO 4.6.2, C, -O3, static | 234.12 | 384.06 | 17.36 | 68.1 |
| CFITSIO 4.6.2, C, Debian package | 285.25 | 380.34 | 14.51 | 74.9 |
| fitsio-pure 0.31.3 (Rust) | 294.36 | 488.65 | 52.7 | 88.1 |
| Gnuastro 0.23, C library | 315.04 | 428.97 | 45.81 | 110.3 |
| nom-tam-fits (Java) | 657.67 | 991.82 | 88.66 | 317.3 |
| Astropy 8.0.3, memmap | 662.94 | 1289.22 | 72.54 | 168.2 |
| Astropy 8.0.3, no memmap | 670.34 | 1460.71 | 151.3 | 148 |
| fitsio 1.4.2 (Python, CFITSIO) | 1036.18 | 1512.76 | 102.82 | 132.9 |

### 32-bit float, tile-compressed Rice, quantised (q4)

File `s_f32_rice_q4.fits.fz`, 4096 × 4096 pixels. Sorted by median.

| Reader | Median ms | p95 ms | MAD ms | Peak RSS MiB |
|---|--:|--:|--:|--:|
| crabfits (Astrocrab), 1 thread | 62.82 | 99.35 | 3.65 | 68 |
| CFITSIO 4.6.2, C, -O3, static | 120.75 | 180.02 | 8.37 | 68.1 |
| Gnuastro 0.23, C library | 121.12 | 140.15 | 7.32 | 79.5 |
| CFITSIO 4.6.2, C, Debian package | 124.87 | 134.85 | 6.33 | 74.8 |
| fits-well 0.5.0, 1 rayon thread | 140.64 | 162.57 | 12.34 | 81.6 |
| fitsio-pure 0.31.3 (Rust) | 158.22 | 200.89 | 13.32 | 77.5 |
| Astropy 8.0.3, memmap | 183.92 | 377.11 | 11.94 | 140.8 |
| Astropy 8.0.3, no memmap | 210.48 | 347.77 | 15.22 | 141.2 |
| fitsio 1.4.2 (Python, CFITSIO) | 351.15 | 434.53 | 13.3 | 126 |

### 32-bit float, tile-compressed GZIP 2, lossless

File `s_f32_gzip2_lossless.fits.fz`, 4096 × 4096 pixels. Sorted by median.

| Reader | Median ms | p95 ms | MAD ms | Peak RSS MiB |
|---|--:|--:|--:|--:|
| crabfits (Astrocrab), 1 thread | 264.97 | 363.34 | 16.93 | 70.4 |
| fits-well 0.5.0, 1 rayon thread | 323.59 | 663.34 | 41.39 | 117.5 |
| CFITSIO 4.6.2, C, -O3, static | 348.14 | 465.4 | 47.72 | 68.3 |
| Gnuastro 0.23, C library | 377.1 | 721.7 | 52.93 | 79.4 |
| CFITSIO 4.6.2, C, Debian package | 388.11 | 744.96 | 92.88 | 74.8 |
| fitsio-pure 0.31.3 (Rust) | 454.48 | 617.83 | 70.7 | 113.5 |
| nom-tam-fits (Java) | 848.04 | 1366.19 | 123.38 | 380.4 |
| Astropy 8.0.3, memmap | 1281.82 | 2423.43 | 189.62 | 161.6 |
| fitsio 1.4.2 (Python, CFITSIO) | 1448.98 | 4026.62 | 259.42 | 126 |
| Astropy 8.0.3, no memmap | 1559.6 | 2585.11 | 491.75 | 161.7 |

<!--/TABLES-->

## Releasing the previous image

The harnesses in Rust, C and Python keep the previous result alive while the next read runs. A separate interleaved test released it first
(`READERS_DROP=1`, 16-bit image, one CPU): `crabfits` 16.78 ms, `fits-well` 17.42, CFITSIO C 17.73 and Astropy memmap 18.08. That is a practical tie.

## Reading a series: a separate A/B

For the routine that reuses memory when `moving` reads several frames of the same size, a separate A/B was measured on 4096 × 4096 images, one thread. The times are for reading **another frame into a reused array,
from the second frame on**, and are of the read routine only, not of the whole command. They vary with the machine and its load.

| Type | Run | Median before → after | p95 before → after | Reads per variant |
|---|---|---|---|--:|
| 16-bit integer | heavy load | 48.67 → 14.00 ms | 77.19 → 23.78 ms | 300 |
| 32-bit float | heavy load | 61.78 → 22.02 ms | 83.15 → 33.49 ms | 200 |
| 16-bit integer | lower load | 17.87 → 12.04 ms | 39.10 → 13.76 ms | 300 |
| 32-bit float | lower load | 25.38 → 17.70 ms | 37.13 → 21.36 ms | 300 |

For an isolated image read into a new vector, no demonstrable improvement was found. The whole `astrocrab moving` command on four real WISE frames was a **tie**
on two cores, with the same trajectories: the change is not a promise that the whole process is faster. Method, data and the reversible patch are in
[`docs/reader-optimisation.md`](https://github.com/Adrihp06/astrocrab/blob/v0.6.3/docs/reader-optimisation.md) and its data in [`docs/reader-optimisation-data/`](https://github.com/Adrihp06/astrocrab/tree/v0.6.3/docs/reader-optimisation-data).

## Limits

- One machine, one CPU, one thread, warm cache, simulated files. A cold cache, other CPUs, real images and several threads can order the readers differently.
- These tables are the whole-image read of the first HDU. Regions of an image, HCOMPRESS, unsigned Rice, 8192 × 8192 images and a real WISE file were measured apart, in the supplement linked below, and are not mixed with these samples.
- Reading pixels is not detecting stars: no figure on this page is a figure of `detect`, `view` or the desktop window.
- Readers differ in what else they do while reading (checks, copies, memory mapping). The memory column is the whole process, so a Python process carries its interpreter.

## More measurements and sources

- Additional measurements and integrity controls (HCOMPRESS, unsigned Rice, 8192 × 8192 and a real WISE file), kept apart from the ten tables above and
  never mixed with their samples: [`docs/readers-extension.md`](https://github.com/Adrihp06/astrocrab/blob/v0.6.3/docs/readers-extension.md).
- The full comparison report, with the inventory of readers, the method and the corrections made on the way: [`docs/readers.md`](https://github.com/Adrihp06/astrocrab/blob/v0.6.3/docs/readers.md).
- The study files, driver and harnesses: [`scripts/readers/`](https://github.com/Adrihp06/astrocrab/tree/v0.6.3/scripts/readers) and the result files [`docs/readers-data/`](https://github.com/Adrihp06/astrocrab/tree/v0.6.3/docs/readers-data).

## Reproduce

The commands that regenerate every file and table are in [`scripts/readers/README.md`](https://github.com/Adrihp06/astrocrab/blob/v0.6.3/scripts/readers/README.md). Download the
[CSV](../examples/readers/single-core-full-read.csv) to check these tables. `python3 scripts/readers_table.py STUDY.csv` rebuilds them from the study file before aggregation.
The earlier timing table of [the FITS reader page](crabfits.html) is kept there as history.
