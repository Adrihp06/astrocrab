# FITS readers: an independent comparison

Question: does Astrocrab have the best FITS reader on the market? This page compares **the reading of the pixels** (open,
find the image, get its physical values as float32), apart from rendering, detection or any later step. It is a
comparison, not a tuning: nothing in the reader was changed, no competitor was tuned to lose, and a reader that cannot do a
case is left out of that case (never shown as "slow").

Everything is in [`scripts/readers/`](../scripts/readers) (harness, driver, report scripts, one reproduction script) and the small
result files in [`docs/readers-data/`](readers-data). Nothing here is built or run by `cargo build`/`cargo test` of the
product. Revision studied: `7d67f8e` (`crabfits` as in this repository; the CLI built from the same tree).
`7d67f8e` is the identifier of the local measurement run, not a public revision. The reader source of that run (`crabfits/src`) is identical in the published release (`git diff 7d67f8e HEAD -- crabfits/src` is empty), so the tree of the tag `v0.6.3` can be used to reproduce it.
This page is the first batch of cases. The extension (four more cases) is a separate document, [readers-extension.md](readers-extension.md), and does not change the table here.

## Short answer

One logical CPU, one thread for everybody, whole 4096² image to float32 physical values, every pixel checked against an
independent parser, 32 interleaved samples per reader (medians; the load average of the shared machine is printed in each table):

* **Plain files: a tie at the top, not a win.** 16-bit: `crabfits` 13.5 ms, `fits-well` 13.6, CFITSIO C 14.8, Astropy
  (memmap) 15.3; float32: `crabfits` 19.4, Astropy (memmap) 20.2, `fits-well` 20.2, then CFITSIO 32.1 and Gnuastro 32.9.
  Differences below 10 % are inside the noise of this machine. CFITSIO is 1.7 times slower than `crabfits` only on float32.
* **Tile-compressed images: Astrocrab is ahead.** Rice 1.6-1.9 times faster than the next reader (CFITSIO, Gnuastro or `fits-well`,
  66 against 104 ms for row tiles, 73 against 132 for 128x128 tiles, 63 against 121 for quantised float32); GZIP_1 and GZIP_2
  about 1.2 times (under load 25-28, so only the median is meaningful). External `.fits.gz`: a tie with CFITSIO and Gnuastro (136, 137, 139 ms).
* **Scaled integers (BZERO, BSCALE+BLANK): ahead by about 1.3 times** over CFITSIO and Gnuastro; `fits-well` is 3 times slower on
  those (55-58 ms). Astropy cannot memory-map them (its own error), without memmap it is 2-3 times slower.
* **Central 256x256 crop**: `crabfits` and `fits-well` tie (0.26-0.29 ms on plain files); CFITSIO takes 2-3 times as long on plain files and ties with `crabfits` on Rice tiles
  (0.42 against 0.37 ms). Gnuastro's call and `fitsio-pure` read the whole image and the harness cuts the crop, so those two
  are not equivalent to a sub-region read.
* **Default threads** are a different question: with the 16 logical CPUs of this machine, `crabfits` reads the plain 16-bit image in about
  a quarter of the one-thread time of the rest (8-10 ms), but only 3 threads run at once on average (CPU/wall 6.1), and on 4 physical cores it is 1.4-1.7 times better than one thread, not 4. No other reader
  that was measured has a parallel path for this file (the section on threads has the evidence).
* **Memory** (isolated process, single read, peak RSS): `crabfits`, CFITSIO C and `fits-well` need the 64 MiB float32 matrix plus about 3-4 MiB;
  Gnuastro, Astropy and `fitsio` (Python) hold the 32 MiB native integers as well (+96 MiB); `fits-well` and Astropy use
  up to 114 and 111 MiB extra on compressed files.
* Where Astrocrab is **not** the best (measured here): in the measured version, the date check (`doctor`) understood none of the five historical `DATE-OBS` forms
  of the NASA samples (wcslib's `datfix` understands 4 of 5; CFITSIO, nom.tam and `fits-well` 2; this is historical, see the note below); on plain files it
  is tied with `fits-well`, CFITSIO C (16-bit) and Astropy memmap; nothing here shows it faster than the reference on a plain 16-bit image.
* Limits of this iteration (see the end): hcompress and PLIO at 4096² were not completed, the 103-case conformance sweep is
  partial, `astfits --verify` was not run.

## Inventory (what was measured, what was only documented)

Independent engines are counted once: the CFITSIO family (CFITSIO C, Gnuastro's `libgnuastro`, `fitsio` for Python, Debian's
libcfitsio) is a **wrapper family**, not independent engines. The Rust crate `fitsio` is CFITSIO; `fitsio-pure` is a pure-Rust
reader and is a different engine.

| Reader | Engine | Version | Status here |
|---|---|---|---|
| `crabfits` | own, Rust (safe) | repository `7d67f8e` | measured |
| `fits-well` | own, Rust, `rayon` | 0.5.0 | measured |
| CFITSIO C | reference C | 4.6.2 (HEASARC tarball, `-O3`, static) and the Debian 13 build | measured (two builds of the same code) |
| Gnuastro `libgnuastro` | CFITSIO wrapper | 0.23 (Debian), `gal_fits_img_read_to_type` | measured (library; the `astfits` tool only for checksums, if present) |
| Astropy `io.fits` | own, Python/C | 8.0.3 (numpy 2.5.5), `memmap` on and off | measured |
| `fitsio` (esheldon) | CFITSIO wrapper | 1.4.2 (bundles CFITSIO 4.6.0) | measured |
| `fitsio-pure` | own, Rust | 0.31.3 | measured |
| `fitsrs` | own, Rust | 0.4.1 | measured (stored numbers only) |
| nom.tam.fits | own, Java | 1.23.1, JDK 21 | measured |
| WCSTools | own, C | 3.9.7 | measured (plain files only) |
| astrogo/fitsio | own, Go | 0.3.0 (repository archived) | measured (stored numbers, no compression) |
| `fits-io` (Rust) | own, Rust | not run | read only: its API normalises images and has no 64-bit integer image |
| qfits (C++) | | not run | the source could not be obtained from the official page |
| FUNTOOLS | | not run | not tried |
| DS9, Siril, TOPCAT/Aladin, Ginga, CARTA, fv, ASTAP, AstroImageJ, PixInsight | GUI programs | not run | **no measurement, no ranking**; some use CFITSIO (their own documentation says so), which makes them one more wrapper of the same engine, not independent evidence |

## Method

* One program per reader with the same arguments, one JSON line out (`RUNNER FILE HDU OP DTYPE REPS WARMUP THREADS`). Each
  repetition **opens the file, reads into a new array and closes**; the sum is made outside the clock. Whole image, central
  256x256 crop, header only. Pixels are float32 physical values (`BSCALE`/`BZERO` applied, `BLANK` as NaN). A library that returns
  only stored numbers is not given the scaling by the harness: it is "unsupported" for scaled files.
* **Truth**: an independent numpy parser for plain files (`fitsref.py`), CFITSIO's `funpack` for lossy compressed ones. Every
  timed case first writes the reader's whole array and compares it **pixel by pixel** (classes: exact, within 1 ulp, close,
  different, unsupported, error, rejected). Only exact (or within 1 ulp) readers are ranked in a case.
* Order shuffled in every round (4 rounds of 8 repetitions, 2 warm-up, 32 samples per reader and case). Warm page cache, never dropped. Median, p95 and MAD;
  a difference under 5 % or 2 MAD is a tie. Peak RSS comes from a **separate process that reads once** (`rsswrap`, so
  it does not inherit the driver's memory): base = open + header only, peak = after the read.
* One logical CPU: `taskset -c 8` on every reader (children and pools inherit it); every parallelism variable is 1 and
  `crabfits`/`fits-well` use their one-thread API. The machine is shared with other jobs and **their load is printed in every
  table**; the readers of a case are interleaved so a load change hits all of them, but tails (p95) under a load average above 10 are not conclusive.
* Corrections to the first version of the harness are listed below and the first data kept in `results/advance`.

### What was corrected on the way (and how much it changes)

| What | Effect |
|---|---|
| Python digest (isfinite mask, filtered copy and a float64 copy of the whole array) was inside the peak RSS | Astropy and fitsio (Python) peak was +272 MiB over base; correct value is +96 (the 32 MiB of native integers and the 64 MiB float32 matrix). Timing was not affected (the digest is outside the clock). |
| First time tables came from a loaded machine (load 5-7 against 3-4) | Astropy 154/172 ms and fitsio (Python) 194 ms were noise; with one fixed CPU they are 15.3, 19.8 and 33.3 ms. The "advance" table is superseded. |
| `ru_maxrss` of a child includes the parent's RSS at `fork` | Fixed with the `rsswrap` wrapper (base 3.1 MiB for `crabfits`). |
| The first full conformance run lost all rows when one case crashed | Rows are written one by one now; the sweep restarts with `--resume`. |
| nom.tam first marked unsupported for scaled files (wrong) | Uses `ImageData.convertTo(float)` now, which applies `BSCALE`/`BZERO`/`BLANK`. |
| The harness keeps the previous result alive while the next one is read (Rust, C and Python alike) | Symmetric; see the section on result lifetime. |

## One CPU, one thread, per type of file

Full image, 4096² unless the name says otherwise, float32 physical values. All tables are generated by
`scripts/readers/single_core_table.py` from `docs/readers-data/single_core/`.

### s_f32_gzip2_lossless.fits.fz, whole image (one logical CPU, f32 physical values, load average 28.11)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 264.97 | 363.34 | 16.93 | 70.4 (3.2+67.2) |
| fits-well-rayon-1 | exact | 32 | 323.59 | 663.34 | 41.39 | 117.5 (3.2+114.3) |
| cfitsio | exact | 32 | 348.14 | 465.4 | 47.72 | 68.3 (3.8+64.5) |
| gnuastro-lib | exact | 32 | 377.1 | 721.7 | 52.93 | 79.4 (15.1+64.3) |
| cfitsio-debian | exact | 32 | 388.11 | 744.96 | 92.88 | 74.8 (10.6+64.2) |
| fitsio-pure | exact | 32 | 454.48 | 617.83 | 70.7 | 113.5 (48.7+64.8) |
| nom-tam-fits | exact | 32 | 848.04 | 1366.19 | 123.38 | 380.4 (339.9+40.5) |
| astropy | exact | 32 | 1281.82 | 2423.43 | 189.62 | 161.6 (51.4+110.2) |
| fitsio-py | exact | 32 | 1448.98 | 4026.62 | 259.42 | 126.0 (36.8+89.2) |
| astropy-nomemmap | exact | 32 | 1559.6 | 2585.11 | 491.75 | 161.7 (51.4+110.3) |

Not ranked in this case: fitsrs: error (panic); wcstools: unsupported (unsupported: tile-compressed image); astrogo-fitsio: unsupported (unsupported: tile-compressed images are not read (the HDU is a binary table for this library))

#### s_f32_plain.fits, whole image (one logical CPU, f32 physical values, load average 3.24)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 19.43 | 22.13 | 0.27 | 67.3 (3.1+64.2) |
| astropy | exact | 32 | 20.15 | 21.09 | 0.24 | 179.2 (51.4+127.8) |
| fits-well-rayon-1 | exact | 32 | 20.24 | 23.49 | 0.48 | 68.2 (3.3+64.9) |
| fitsio-py | exact | 32 | 28.29 | 30.54 | 0.57 | 125.4 (36.6+88.8) |
| astropy-nomemmap | exact | 32 | 29.42 | 35.56 | 0.99 | 179.3 (51.2+128.1) |
| cfitsio-debian | exact | 32 | 32.12 | 116.37 | 0.65 | 74.6 (10.5+64.1) |
| cfitsio | exact | 32 | 32.13 | 36.23 | 1.52 | 68.0 (3.8+64.2) |
| gnuastro-lib | exact | 32 | 32.89 | 97.2 | 1.84 | 79.3 (15.0+64.3) |
| wcstools | exact | 32 | 37.12 | 40.25 | 0.63 | 130.0 (1.9+128.1) |
| fitsio-pure | exact | 32 | 48.66 | 54.6 | 1.28 | 131.0 (66.8+64.2) |
| astrogo-fitsio | exact | 32 | 56.41 | 69.19 | 3.01 | 196.6 (68.4+128.2) |
| fitsrs | exact | 32 | 91.75 | 96.62 | 1.26 | 67.0 (3.1+63.9) |
| nom-tam-fits | exact | 32 | 135.21 | 225.17 | 27.49 | 189.7 (59.0+130.7) |

#### s_f32_rice_q4.fits.fz, whole image (one logical CPU, f32 physical values, load average 9.23)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 62.82 | 99.35 | 3.65 | 68.0 (3.2+64.8) |
| cfitsio | exact | 32 | 120.75 | 180.02 | 8.37 | 68.1 (3.8+64.3) |
| gnuastro-lib | exact | 32 | 121.12 | 140.15 | 7.32 | 79.5 (15.1+64.4) |
| cfitsio-debian | exact | 32 | 124.87 | 134.85 | 6.33 | 74.8 (10.5+64.3) |
| fits-well-rayon-1 | exact | 32 | 140.64 | 162.57 | 12.34 | 81.6 (3.5+78.1) |
| fitsio-pure | exact | 32 | 158.22 | 200.89 | 13.32 | 77.5 (12.6+64.9) |
| astropy | exact | 32 | 183.92 | 377.11 | 11.94 | 140.8 (51.4+89.4) |
| astropy-nomemmap | exact | 32 | 210.48 | 347.77 | 15.22 | 141.2 (51.4+89.8) |
| fitsio-py | exact | 32 | 351.15 | 434.53 | 13.3 | 126.0 (36.7+89.3) |
| nom-tam-fits | within 1 ulp | 32 | 381.13 | 533.85 | 56.7 | 295.3 (250.9+44.4) |

Not ranked in this case: fitsrs: unsupported (unsupported: the library returns stored numbers only (BSCALE=1, BZERO=0, BLANK=true)); wcstools: unsupported (unsupported: tile-compressed image); astrogo-fitsio: unsupported (unsupported: tile-compressed images are not read (the HDU is a binary table for this library))

#### s_i16_bscale_blank.fits, whole image (one logical CPU, f32 physical values, load average 8.53)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 21.02 | 45.76 | 0.78 | 67.5 (3.2+64.3) |
| cfitsio | exact | 32 | 26.73 | 30.68 | 1.05 | 68.0 (3.8+64.2) |
| cfitsio-debian | exact | 32 | 27.12 | 31.59 | 1.15 | 74.6 (10.4+64.2) |
| gnuastro-lib | exact | 32 | 30.65 | 38.88 | 3.8 | 79.0 (15.0+64.0) |
| fitsio-pure | exact | 32 | 35.74 | 45.25 | 2.59 | 98.9 (35.1+63.8) |
| astropy-nomemmap | exact | 32 | 47.03 | 362.08 | 3.81 | 147.6 (51.3+96.3) |
| fits-well-rayon-1 | exact | 32 | 58.48 | 66.07 | 3.75 | 68.1 (3.2+64.9) |
| nom-tam-fits | exact | 32 | 481.21 | 614.52 | 63.78 | 236.1 (47.4+188.7) |

Not ranked in this case: astropy: error (ValueError: Cannot load a memory-mapped image: BZERO/BSCALE/BLANK header keywords present. Set memmap=False.); fitsio-py: different; fitsrs: unsupported (unsupported: the library returns stored numbers only (BSCALE=1.5, BZERO=250.25, BLANK=true)); wcstools: unsupported (unsupported: the library has no BLANK handling (BLANK=-32768)); astrogo-fitsio: unsupported (unsupported: the library returns stored numbers only (BSCALE, BZERO or BLANK in the header))

#### s_i16_gzip1.fits.fz, whole image (one logical CPU, f32 physical values, load average 24.91)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 186.98 | 222.56 | 16.37 | 68.8 (3.2+65.6) |
| fits-well-rayon-1 | exact | 32 | 224.8 | 447.53 | 26.8 | 92.2 (3.2+89.0) |
| cfitsio | exact | 32 | 234.12 | 384.06 | 17.36 | 68.1 (3.8+64.3) |
| cfitsio-debian | exact | 32 | 285.25 | 380.34 | 14.51 | 74.9 (10.6+64.3) |
| fitsio-pure | exact | 32 | 294.36 | 488.65 | 52.7 | 88.1 (23.4+64.7) |
| gnuastro-lib | exact | 32 | 315.04 | 428.97 | 45.81 | 110.3 (15.0+95.3) |
| nom-tam-fits | exact | 32 | 657.67 | 991.82 | 88.66 | 317.3 (219.8+97.5) |
| astropy | exact | 32 | 662.94 | 1289.22 | 72.54 | 168.2 (51.4+116.8) |
| astropy-nomemmap | exact | 32 | 670.34 | 1460.71 | 151.3 | 148.0 (51.4+96.6) |
| fitsio-py | exact | 32 | 1036.18 | 1512.76 | 102.82 | 132.9 (36.8+96.1) |

Not ranked in this case: fitsrs: wrong size; wcstools: unsupported (unsupported: tile-compressed image); astrogo-fitsio: unsupported (unsupported: tile-compressed images are not read (the HDU is a binary table for this library))

#### s_i16_plain.fits, whole image (one logical CPU, f32 physical values, load average 3.64)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 13.47 | 14.41 | 0.32 | 67.5 (3.1+64.4) |
| fits-well-rayon-1 | exact | 32 | 13.63 | 15.77 | 0.29 | 68.2 (3.3+64.9) |
| cfitsio | exact | 32 | 14.8 | 18.07 | 0.37 | 68.0 (3.8+64.2) |
| astropy | exact | 32 | 15.32 | 16.7 | 0.27 | 147.2 (51.2+96.0) |
| astropy-nomemmap | exact | 32 | 19.82 | 21.97 | 0.78 | 147.3 (51.2+96.1) |
| cfitsio-debian | exact | 32 | 20.13 | 22.03 | 0.53 | 74.7 (10.4+64.3) |
| wcstools | exact | 32 | 23.25 | 24.2 | 0.61 | 98.0 (1.9+96.1) |
| gnuastro-lib | exact | 32 | 26.81 | 27.95 | 0.25 | 110.1 (15.0+95.1) |
| fitsio-pure | exact | 32 | 29.39 | 31.4 | 0.46 | 99.0 (35.0+64.0) |
| fitsio-py | exact | 32 | 33.3 | 34.74 | 0.45 | 132.5 (36.6+95.9) |
| astrogo-fitsio | exact | 32 | 45.73 | 49.02 | 0.66 | 132.6 (36.3+96.3) |
| fitsrs | exact | 32 | 142.73 | 145.54 | 0.48 | 67.1 (3.1+64.0) |
| nom-tam-fits | exact | 32 | 168.66 | 222.8 | 30.23 | 237.9 (58.9+179.0) |

#### s_i16_plain.fits.gz, whole image (one logical CPU, f32 physical values, load average 8.67)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 136.38 | 172.41 | 16.43 | 99.7 (35.6+64.1) |
| cfitsio-debian | exact | 32 | 136.78 | 159.92 | 3.32 | 106.3 (42.1+64.2) |
| cfitsio | exact | 32 | 139.02 | 179.4 | 13.52 | 99.9 (35.8+64.1) |
| gnuastro-lib | exact | 32 | 148.28 | 159.93 | 5.2 | 110.1 (45.8+64.3) |
| fitsio-pure | exact | 32 | 150.76 | 177.98 | 8.61 | 104.9 (59.5+45.4) |
| astropy-nomemmap | exact | 32 | 285.64 | 371.95 | 18.8 | 148.1 (52.1+96.0) |
| astropy | exact | 32 | 286.5 | 374.42 | 11.36 | 148.3 (52.1+96.2) |
| nom-tam-fits | exact | 32 | 366.72 | 588.84 | 55.62 | 239.2 (86.9+152.3) |
| fitsio-py | exact | 32 | 405.11 | 710.64 | 46.54 | 164.8 (68.6+96.2) |

Not ranked in this case: fitsrs: unsupported (unsupported: no .fits.gz in the API used (the gz module exists but the plain reader needs a seekable file)); wcstools: error (fitsrhead failed); astrogo-fitsio: unsupported (unsupported: no .fits.gz); fits-well-rayon-1: unsupported (unsupported: the library reads no .fits.gz (its documentation says to inflate first))

#### s_i16_rice_rows.fits.fz, whole image (one logical CPU, f32 physical values, load average 10.26)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 66.07 | 82.61 | 6.64 | 68.3 (3.2+65.1) |
| cfitsio | exact | 32 | 104.31 | 125.21 | 6.36 | 68.1 (3.9+64.2) |
| fits-well-rayon-1 | exact | 32 | 113.69 | 154.12 | 12.53 | 87.1 (3.2+83.9) |
| fitsio-pure | exact | 32 | 123.28 | 175.05 | 15.01 | 83.1 (18.4+64.7) |
| cfitsio-debian | exact | 32 | 123.81 | 146.38 | 10.92 | 74.9 (10.6+64.3) |
| gnuastro-lib | exact | 32 | 135.15 | 199.43 | 16.98 | 110.3 (15.0+95.3) |
| astropy | exact | 32 | 136.91 | 217.9 | 8.62 | 162.8 (51.3+111.5) |
| astropy-nomemmap | exact | 32 | 187.34 | 991.98 | 59.02 | 147.6 (51.3+96.3) |
| fitsio-py | exact | 32 | 333.07 | 1050.84 | 38.85 | 132.8 (36.7+96.1) |
| nom-tam-fits | exact | 32 | 393.67 | 558.82 | 49.42 | 265.0 (154.0+111.0) |

Not ranked in this case: fitsrs: wrong size; wcstools: unsupported (unsupported: tile-compressed image); astrogo-fitsio: unsupported (unsupported: tile-compressed images are not read (the HDU is a binary table for this library))

#### s_i16_rice_t128.fits.fz, whole image (one logical CPU, f32 physical values, load average 13.18)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 72.68 | 101.86 | 7.97 | 68.1 (3.1+65.0) |
| cfitsio-debian | exact | 32 | 132.19 | 205.29 | 14.16 | 76.4 (10.5+65.9) |
| cfitsio | exact | 32 | 146.39 | 169.07 | 13.83 | 70.1 (3.8+66.3) |
| gnuastro-lib | exact | 32 | 146.92 | 169.79 | 14.88 | 110.3 (14.9+95.4) |
| fitsio-pure | exact | 32 | 147.54 | 184.47 | 16.21 | 82.4 (18.2+64.2) |
| fits-well-rayon-1 | exact | 32 | 151.34 | 204.69 | 26.24 | 87.3 (3.3+84.0) |
| astropy | exact | 32 | 164.21 | 441.81 | 35.43 | 162.8 (51.2+111.6) |
| astropy-nomemmap | exact | 32 | 311.82 | 519.03 | 121.24 | 147.6 (51.3+96.3) |
| nom-tam-fits | exact | 32 | 370.21 | 579.58 | 35.82 | 304.6 (226.9+77.7) |
| fitsio-py | exact | 32 | 385.72 | 748.33 | 87.26 | 132.9 (36.8+96.1) |

Not ranked in this case: fitsrs: wrong size; wcstools: unsupported (unsupported: tile-compressed image); astrogo-fitsio: unsupported (unsupported: tile-compressed images are not read (the HDU is a binary table for this library))

#### s_u16_bzero.fits, whole image (one logical CPU, f32 physical values, load average 9.59)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 16.92 | 24.51 | 1.91 | 67.3 (3.2+64.1) |
| cfitsio | exact | 32 | 22.42 | 41.23 | 2.88 | 67.9 (3.8+64.1) |
| cfitsio-debian | exact | 32 | 26.88 | 45.77 | 3.0 | 74.7 (10.5+64.2) |
| fitsio-pure | exact | 32 | 31.72 | 36.22 | 1.17 | 99.0 (35.0+64.0) |
| wcstools | exact | 32 | 32.37 | 40.33 | 4.15 | 97.9 (2.0+95.9) |
| gnuastro-lib | exact | 32 | 35.4 | 42.64 | 1.3 | 110.0 (15.0+95.0) |
| astropy-nomemmap | exact | 32 | 40.26 | 53.62 | 2.52 | 147.4 (51.2+96.2) |
| fits-well-rayon-1 | exact | 32 | 55.01 | 77.53 | 5.23 | 68.3 (3.2+65.1) |
| fitsio-py | exact | 32 | 66.98 | 110.31 | 8.18 | 132.5 (36.6+95.9) |
| nom-tam-fits | exact | 32 | 443.11 | 716.4 | 45.5 | 239.0 (59.0+180.0) |

Not ranked in this case: astropy: error (ValueError: Cannot load a memory-mapped image: BZERO/BSCALE/BLANK header keywords present. Set memmap=False.); fitsrs: unsupported (unsupported: the library returns stored numbers only (BSCALE=1, BZERO=32768, BLANK=false)); astrogo-fitsio: unsupported (unsupported: the library returns stored numbers only (BSCALE, BZERO or BLANK in the header))

#### s_f32_plain.fits, central 256x256 (one logical CPU, f32 physical values, load average 14.15)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 0.29 | 0.35 | 0.01 |  |
| fits-well-rayon-1 | exact | 32 | 0.32 | 0.45 | 0.06 |  |
| cfitsio | exact | 32 | 0.78 | 1.02 | 0.07 |  |
| fitsio-py | exact | 32 | 0.91 | 1.16 | 0.09 |  |
| astropy | exact | 32 | 3.62 | 3.99 | 0.17 |  |
| astropy-nomemmap | exact | 32 | 4.97 | 5.88 | 0.21 |  |
| gnuastro-lib | exact | 32 | 51.84 | 66.68 | 4.39 |  |
| fitsio-pure | exact | 32 | 53.47 | 72.68 | 7.89 |  |

#### s_i16_plain.fits, central 256x256 (one logical CPU, f32 physical values, load average 16.26)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 0.26 | 0.29 | 0.01 |  |
| fits-well-rayon-1 | exact | 32 | 0.26 | 0.44 | 0.04 |  |
| cfitsio | exact | 32 | 0.62 | 0.97 | 0.09 |  |
| fitsio-py | exact | 32 | 0.93 | 1.14 | 0.09 |  |
| astropy | exact | 32 | 3.68 | 4.81 | 0.5 |  |
| astropy-nomemmap | exact | 32 | 4.7 | 5.67 | 0.18 |  |
| fitsio-pure | exact | 32 | 21.99 | 25.11 | 0.64 |  |
| gnuastro-lib | exact | 32 | 34.58 | 43.66 | 1.04 |  |

#### s_i16_rice_t128.fits.fz, central 256x256 (one logical CPU, f32 physical values, load average 15.25)

| Reader | Check | n | Median ms | p95 ms | MAD ms | Peak RSS MiB (base+extra) |
|---|---|---|---|---|---|---|
| crabfits-api-1t | exact | 32 | 0.37 | 0.47 | 0.05 |  |
| cfitsio | exact | 32 | 0.42 | 0.56 | 0.01 |  |
| fits-well-rayon-1 | exact | 32 | 0.69 | 0.81 | 0.03 |  |
| fitsio-py | exact | 32 | 1.43 | 1.89 | 0.1 |  |
| fitsio-pure | exact | 32 | 4.33 | 5.44 | 0.36 |  |
| astropy-nomemmap | exact | 32 | 4.35 | 5.25 | 0.23 |  |
| astropy | exact | 32 | 5.22 | 6.33 | 0.61 |  |
| gnuastro-lib | exact | 32 | 162.8 | 205.79 | 12.84 |  |

## Threads: how many exist and how many read

Measured with `scripts/readers/threads_study.py probe`: a loop of the same read in its own process, 3 s steady window (imports and
JIT outside it), `/proc/PID/task` sampled about every millisecond, CPU seconds per wall second from the kernel's accounting.
"Created" is not "working". Data: `docs/readers-data/probe_i16.csv`. Case: `s_i16_plain.fits`.

| Reader | 1 CPU (taskset) | 4 CPUs on 4 physical cores | Default (16 logical CPUs, no flags) |
|---|---|---|---|
| `crabfits` default (`available_parallelism`, respects affinity) | 1 thread | 4 threads per read, up to 4 running, 2.4-2.5 CPU/wall | 16 threads per read, up to 16 running, 6.1 CPU/wall |
| `fits-well` (default and one thread) | 1 | 1 (no parallel path for 16-bit) | 1 |
| CFITSIO C / Debian, Gnuastro `gal_fits_img_read_to_type`, WCSTools, `fitsio-pure`, `fitsrs` | 1 | 1 | 1 |
| Astropy (memmap or not), `fitsio` (Python) | 1 working; OpenBLAS idle threads created (1, 4, 16 = affinity) | 1 working | 1 working (16 OpenBLAS threads created, idle) |
| nom.tam (Java) | 13 JVM threads (JIT, GC); 1 reads | same | 33 threads; CPU/wall 1.4 (compiler and GC), the read is 1 thread |
| astrogo (Go) | 4 runtime threads, 1-2 work | up to 7 | 9 runtime threads, CPU/wall 1.0 |

* `crabfits` starts its threads **inside each read** (scoped threads, no pool): a read of less than 4 MiB of output always uses one thread,
  larger ones use up to `--threads` or the number of CPUs available to the process. "16 available" is not "16 active": the mean number
  running was about 3 because a plain 32 MiB read is short and is cut in chunks of work.
* What each command does in this repository (read from `src/`): `detect` and `doctor` call `detect::read_file` with
  `--threads` or `available_parallelism`, and **`--threads` does control the reader** (`crabfits::open(..).threads(n)`). `view`
  opens with `fits::open`, which reads the header and the WCS only (no pixels); it reads the pixels through the same
  `detect::read_file`, with `--threads`. `identify` ignores `--threads` (always all CPUs). `cutout` reads with one thread.
* Gnuastro was run **without** `--numthreads` and through `gal_fits_img_read_to_type`: 1 working thread in the three regimes.

## Where Astrocrab is not the best

* One thread, plain 16-bit and float32: tie with `fits-well`, within 10 % of CFITSIO C; Astropy `memmap` is level with them on 16-bit.
* The default thread count helps only above the small-read threshold and the gain is about 1.4 times on 4 physical cores, not 4.
* `fits-well`, `fitsrs`, astrogo and WCSTools read no `.fits.gz`; CFITSIO, Gnuastro, `fitsio-pure`, Astropy, nom.tam and `crabfits` do.
* **Historical table.** The study ran the `doctor` that came before the dd/mm/yy fix. With it the date check understood 0 of 5 historical `DATE-OBS`. In the integrated 0.6.3 `doctor` recognises 4 of 5 (FOC, FOS, HRS, UIT; not EUVE `'30/04/97 GMT'`), shows them as a warning and does not assume an hour that is not there (`docs/doctor.md`). That change belongs to `doctor` only: the other commands still do not infer an instant from a date without a time. The row below is kept as measured.
* The date check of `doctor` (as measured, before that fix) understood 0 of 5 historical `DATE-OBS` (EUVE `'30/04/97 GMT'`, FOC `' 2/07/96'`, FOS `'22/04/93'`,
  HRS `' 4/07/92'`, UIT `'13/03/95'`); `astropy.wcs` (wcslib `datfix`) understands 4, CFITSIO `ffs2dt` 2, nom.tam 2, fits-well 2.
  Data: `docs/readers-data/date.csv`. The cube case: `doctor` checks only the first plane (documented limit).
* Reading an HDU is not interpreting WCS or dates, and not validating every pixel; this page measures the first.
* A DATASUM/CHECKSUM comparison with `astfits --verify` was prepared (`checksum_study.py`) and **not run** in this iteration, so nothing is claimed about it.

## Result lifetime in the timing loops

In the loops of the Rust, C and Python runners the result of the previous repetition stays alive until the next read has
finished (assignment after the call), so two matrices coexist in the loop. It is the same in all three, and the memory figures come from a
separate single-read process, where there is one matrix. `READERS_DROP=1` makes the runners release the previous result before the next
read. Interleaved on one CPU (`READERS_AB=1`, files `drop_*.csv`, load 14-16): 16-bit `crabfits` 18.7 to 16.8 ms (-10 %), `fits-well` 18.7 to 17.4 (-7 %),
CFITSIO 18.8 to 17.7 (-6 %), Astropy 19.4 to 18.1 (-7 %); float32 (load 14, noisy) `crabfits` -3 %, `fits-well` -24 %, CFITSIO -7 %, Astropy -17 %. Every reader gets faster, the order and the ties
of the 16-bit case do not change; absolute numbers in the tables above are with the previous result alive, and are 3-10 % slower for all of them.

## Limits and the next iteration

* **Not completed**: HCOMPRESS and PLIO at 4096² (the HCOMPRESS run was stopped for time under a machine load of 25-50 from other
  jobs; small PLIO/HCOMPRESS files exist only in the conformance set), u16 Rice, 8192², float32 native multi-thread repetitions, and the
  whole-process (cold start) and CLI (`astrocrab -v detect` reading step) tables.
* **Conformance sweep partial**: `study.py verify` over the 103 generated files and 15 readers finished only 4 files
  (`docs/readers-data/verify_partial.csv`): all are exact for `crabfits`, CFITSIO and the others that support the case; Astropy memmap fails on scaled
  files by design and `fitsio` (Python) leaves `BLANK` pixels as numbers. Every timed case was checked pixel by pixel (the `Check` column), which is what the rankings rest on.
  Truncated files, tables, cubes, random groups, IUE and other historical cases are **not** covered by this iteration.
* **Machine**: shared, load average 3-54 during the measurements (printed per table), CPU 8 pinned for every reader, powersave governor; absolute times are
  for comparison inside a case only. GZIP_1/2 and Rice p95 tails are not conclusive.
* Not measured: `fits-io`, qfits, FUNTOOLS, DS9, Siril, TOPCAT/Aladin, Ginga, CARTA, fv, ASTAP, AstroImageJ, PixInsight. Another iteration is needed for
  those, for the unfinished cases above and for a rerun of the whole matrix on an idle machine.
* Earlier "advance" tables (`results/advance`, load 5-7, previous-result-alive loop) are superseded by the tables above; never mix numbers across loads.
* Crop of Gnuastro (`gal_fits_img_read_to_type`) and `fitsio-pure` is not equivalent: they read the whole image first.
* Baseline binaries and inputs to repeat an A/B are kept outside the repository (SHA-256 in `docs/readers-data/baseline-SHA256SUMS`).

