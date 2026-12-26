# Readers study: scripts

Scripts of the comparison of FITS readers described in [`docs/readers.md`](../../docs/readers.md). **Nothing here is built
or run by Astrocrab, `cargo build` or `cargo test`**: the Rust harness is its own project (it has an empty `[workspace]`
table, so Cargo does not take it for a member), and no dependency of it reaches the product.

| Path | What it is |
|---|---|
| `reproduce.sh` | Everything, from the network to `results/tables.md`, under one working folder (`WORK`). Installs nothing in the system. |
| `gen_data.py`, `fitsref.py` | Deterministic test files and an independent "truth" reader (numpy only; CFITSIO `fpack`/`funpack` write the tile-compressed files). |
| `study.py` | The driver: `verify`, `speed`, `memory`, `process`, `cli`, `env`. One protocol for every reader (below). |
| `threads_study.py` | One-CPU / four-physical-core / normal regimes with `taskset`, the thread probe (`probe`), interleaved speed with exactness check (`speed`, `--op full|center`) and peak RSS (`memory`). `READERS_AB=1` adds "+drop" twins (previous result released before the next read). |
| `run_single_core.sh`, `single_core_table.py` | The one-CPU matrix by type of file and its Markdown tables. |
| `checksum_study.py` | `DATASUM`/`CHECKSUM`: Astrocrab, CFITSIO, Astropy, `astfits --verify`, `fitsverify`. |
| `date_study.py` | Which reader turns the old `dd/mm/yy` `DATE-OBS` of the NASA samples into a date. |
| `report.py` | Markdown tables from the CSV files. |
| `rust/` | `readers-harness`: crabfits (the path dependency of this repository), fitsio-pure, fits-well, fitsrs. |
| `c/` | CFITSIO (our `-O3` build and the Debian library), Gnuastro 0.23 `libgnuastro`, WCSTools 3.9.7. |
| `py_runner.py` | Astropy (`memmap` on and off) and fitsio (esheldon). |
| `java/`, `go/` | nom.tam.fits 1.23.1 and astrogo/fitsio 0.3.0. |

## The protocol

Every runner is one program that takes the same arguments and prints one JSON line:

```
RUNNER FILE HDU OP DTYPE REPS WARMUP THREADS [PLANE|-] [DUMP]
  HDU    0-based        OP     header | full | center (256 x 256 around the middle)        DTYPE f32 | f64
```

Each repetition opens the file, finds the HDU, reads the pixels into a **new** array and closes the file; the sum of the
result is made outside the clock and, with `DUMP`, the array is written raw so `study.py verify` can compare *every pixel*
with the truth. A reader that cannot do something says `unsupported` (never a time); one that fails says `error`.

## Rules the numbers follow

* The common output is a float32 array (or float64) with `BSCALE`/`BZERO` applied and the pixels without data as NaN. A
  library that only returns stored numbers is *not* given the scaling by the harness: it is marked unsupported for scaled files.
* The system cache is warm and is never dropped. Order is shuffled in every round. One thread unless the row says otherwise.
* A reader is ranked in a case only when its pixels are exact (or within 1 ulp) against the independent truth.
