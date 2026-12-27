# Single-thread read of `crabfits`: criteria, measurements and what changed

These measurements describe the reader and the exposure loop shipped in `v0.6.3`.
To repeat the historical tests, use a checkout of that tag. The reverse patch
in section 8 applies to that tree. Later versions share the open input between
the header and the pixel read, so their loading functions have different signatures.
The [comparison with other readers](readers.md) is a separate study.

## 1. Criteria, fixed before touching the engine

* Same public path as the CLI: `crabfits::open(file)` → `image(0)` → `region::<f32>(all ranges)` → drop. One timed read =
  open + read of the whole image into a **new** `Vec<f32>` + close. File read from disk with a hot page cache; the user's
  FITS is never written. The sum used to check the pixels is outside the clock.
* One thread (`taskset` to one logical CPU, `RAYON_NUM_THREADS=1`; `crabfits` itself uses one thread for < 4 MiB reads
  and `.threads(n)` otherwise, nothing was changed there). No change in precision, work asked, validation or threads.
* Reference and candidate binaries are built from the same harness source, same flags (opt-level 3, thin LTO,
  codegen-units 1, no `target-cpu`), same toolchain (`scripts/reader-ab/build.sh`), the reference built from `git archive <revision before the change>`.
* Interleaved A/B and B/A in blocks (A B / B A / A B ...; each element is an independent process doing 26 reads: rep 0
  is the first read of the process, "cold in process", and is reported apart; reps 1..25 are "warm"). At least 3
  blocks, ≥ 200 warm reads per variant (here 300 for the central case). **Nothing is discarded**: p50, p95, p99, max,
  IQR, MAD, per-block p50/p95, paired per-block deltas, CPU time of the thread, minor faults, voluntary and involuntary
  context switches, peak RSS (`VmHWM`) and the load average at the time.
* A change stays only if p50 **and** p95 improve repeatedly and by more than the A/A noise measured the same day.
  No performance test is added to CI. Correctness tests are.
* Safe Rust only (`unsafe_code = "forbid"`), no new dependency, no `target-cpu`.

## 2. Conditions of this session (important to read the numbers)

AMD Ryzen 7 7735U (Zen 3+), 16 logical CPUs, governor `powersave`, shared server with **load average 10 to 35** during
the runs (other people's `rustc`, `cc1`), THP `enabled=always`, `defrag=madvise`, memory fragmented (few free 2 MiB
blocks). Measurements used logical CPU 12 (SMT sibling 13 was not controlled and was often busy); builds used
`taskset -c 12,13,14,15` and never ran during a measurement. Absolute times are therefore 3 to 4 times those of the
study's quiet baseline (13.5 ms for i16); only paired, interleaved comparisons count.

## 3. Where the time goes (central case, `s_i16_plain.fits`, 4096², i16 → f32)

Final runs, one vector alive at a time (files `F*` of the author's raw data; the earlier runs kept the previous vector alive, 133 MB peak, and are kept
as an earlier version of the harness). Peak RSS of the process, `VmHWM`: 68.2 MB for both reference and candidate
(3 MB base + 64 MiB vector), the same as the 67.5 MiB measured earlier. Median of 5 interleaved rounds, CPU 12, loaded server:

| step | p50 (ms), rounds 1..5 |
|---|---|
| touch every element of a fresh 64 MiB `Vec<f32>` (floor of "a new vector") | 46.2 47.3 55.4 52.1 46.3 |
| full read into a **new** vector (the definition of the case) | 47.4 50.0 53.9 51.4 45.9 |
| full read into a **reused** vector | 15.3 14.1 13.9 15.3 20.5 |
| only the system reads of the 32 MiB (64 KiB / 256 KiB / 1 MiB chunks) | 5.4 to 6.1, no difference between sizes |

Conclusions measured, not assumed:

1. A read into a new vector costs **the same as only touching a new vector**: the cost is the first touch of 64 MiB (16 384
   minor faults per read, each zeroed by the kernel), not the reader. Into an already faulted vector it takes a third.
2. **Huge pages explain the slow and fast reads.** Per read, the new vector either gets 2 MiB pages (≈ 550 minor faults;
   author's raw data: p50 16.3 ms for i16, 20.9 ms for f32) or 4 KiB pages (≈ 16 400 faults; same run: p50 32.7 / 40.3 ms).
   In the heavy-load runs (load average 25 to 50) practically every read got 4 KiB pages. THP is `enabled=always`,
   `defrag=madvise`: without `madvise` the kernel will not compact memory to give a huge page, and free 2 MiB blocks are
   scarce on this shared server. So the 2 to 3 times slower reads, and the p95/p99 tail of "new vector" reads, follow the
   availability of huge pages at that moment, which a reader in safe Rust cannot ask for (`madvise` needs `unsafe` or a
   dependency). It is a platform cost to report separately, not a property of the reader.
3. CPU time of the thread ≈ wall time and context switches are few: the tail is kernel work, not waiting.
4. Chunk size for the system reads did not matter (≈ 5.4 to 6.1 ms at 64 KiB to 1 MiB); the position-in-page idea of the
   earlier idea list was therefore not pursued: the whole system-read part is 5 ms of 15.
5. The conversion and 64 MiB of stores (≈ 8 ms) are bound by memory stores, not arithmetic (negative result in §4).
6. So the case that was asked, a **new** 64 MiB vector, is at the floor of the platform in safe Rust and **has no honest
   improvement left in the engine**. The improvement that exists is for sequences (§5).

## 4. Attempts, including those that did not help (raw CSVs kept by the author)

| attempt | result | decision |
|---|---|---|
| Convert i8/u8/i16/u16/i32 through `i32` instead of `i64` (exact), stored `f32`→`f32` without going through `f64` | `into` mode i16: p50 14.13 vs 13.78 ms (+1.8 %, A/A noise ±5 %); f32: 18.3 vs 18.2 ms. Compiler already produced the same code or the stores bound it | reverted (`t1_into.csv`, `t2_*.csv`) |
| Size hint (ISIZE of the gzip trailer) for the buffer of `.fits.gz` | page faults 24 263 → 21 514, p50 203.7 → 210.5 ms (noise); inflate dominates | reverted (`t3_gz.csv`) |
| Chunk 64 KiB / 256 KiB / 1 MiB for system reads | 4.6 to 6.2 ms, no plateau different from noise | not changed |
| Rice / GZIP / HCOMPRESS | decoder already uses 64-bit refills and several numbers per refill; no profile showed a cheap safe win in the time of this phase | not changed, left as margin (§7) |

## 5. What was changed (and what it means)

`astrocrab moving` reads its exposures one after another; each time it asked for a **new** pixel vector, detected, and dropped
it. `detect::read_file_into` now takes a vector of exactly the pixels of the image (the one of the previous exposure) and
fills it with `Image::region_into`; `moving::frames::load` keeps it in `Load::spare` between exposures. Every pixel is
overwritten, so the values are those of a new vector (tests below). Peak memory does not grow: the old vector is the
one that would have been freed just before. A different size, an error or a `--part` change falls back to a new vector.
No other command changed; `detect`, `compare`, `view` and the library `read()` keep their new-vector definition.

Benefit **of the read call**, same binary (candidate), same CPU, interleaved ABBA/BAAB, 6 (i16) and 4 (f32) blocks of 2
processes × 25 warm reads, nothing discarded (`F2_*`, `F4_*`, with their `.summary.txt`):

| 4096² → f32 | new vector p50 / p95 / p99 | reused vector p50 / p95 / p99 | paired per block |
|---|--:|--:|--:|
| i16 (300 warm reads each) | 48.7 / 77.2 / 99.7 ms | 14.0 / 23.8 / 33.2 ms | p50 −69 to −74 % (6/6 blocks), p95 −66 to −75 % |
| f32 (200 warm reads each) | 61.8 / 83.1 / 94.4 ms | 22.0 / 33.5 / 42.3 ms | p50 −62 to −66 % (4/4), p95 −54 to −71 % |
| earlier run, two vectors alive (`central_*_new_vs_reuse`) | i16 62.1 / 112.1 | 16.1 / 29.0 | −69 to −77 % |

This is a speed-up of **one subroutine** (the read of the 2nd and later exposures of the same size). It is not a promise
of the speed of the command: the detection that follows each read was not measured here and is likely much larger. The
first exposure and the definition "new vector" are unchanged. `moving` end-to-end timing was not taken in this phase.

## 6. A/A and reference vs candidate of the central case (new vector)

Reference and candidate share the exact `crabfits` code for this case (the commit changes only `src/` and tests), so this
is an A/A by construction, and it shows the noise floor:

* `F1_i16_ref_vs_cand.*` (300 warm reads each, 6 blocks, load average ≈ 26): p50 38.6 vs 40.1 ms, p95 55.3 vs 52.7,
  p99 64.0 vs 57.0; per-block p50 deltas +5.5 +1.1 +3.1 +2.8 +1.2 +1.3 % (all positive), p95 deltas −17 +7 −5 +3 +3 −9 %.
  Two binaries with identical engine code differ by up to ~2.5 % in p50: layout/noise, neither an improvement nor a
  regression. Peak RSS 68.2 MB both. Reads with 4 KiB pages: 286 of 300 (A), 282 of 300 (B); the few with huge pages took
  17.8 ms.
* `F3_f32_ref_vs_cand.*` (200 reads each, 4 blocks, CPU 14): p50 55.8 vs 54.9 ms, p95 95.7 vs 81.1, per-block p50
  +6 −14 −19 +13 %: ties.
* Earlier A/A with two copies of the reference binary (`central_i16_aa_ref_ref.*`): p50 52.7 vs 52.4, p95 74.0 vs 69.8.

Everything under about ±5 % in p50 and ±20 % in p95 per block is a tie on this server.

## 7. Where there is margin left

* Fresh memory: only the platform (huge pages by `madvise`, pre-faulted pools) can lower it; both need `unsafe` or a
  dependency. A pool of vectors for other commands that read many images is possible in the same way as `moving`.
* Rice (~130 ms loaded for 4096² i16), GZIP_1 (~260 ms), HCOMPRESS (~320 ms), `.fits.gz` (~280 ms): decoding is the cost
  (cumulative sum dependency in Rice, inflate in gzip). Worth a profile of its own.
* A cleaner measurement needs a quiet machine; the numbers above should be repeated when the load average is below 4.

## 8. Reproduce (no private revision needed)

The engine is the same for reference and candidate in the central case, so both modes run from one build:

```sh
export P95=$HOME/reader-ab-work                  # any writable folder; the same value for every command below
READER_AB_CPUS=12,13,14,15 scripts/reader-ab/build.sh   # CPUs for the build (this is the default; empty = no taskset); stops if cargo fails
export DATA=/path/to/the/two/4096x4096/files
python3 -I scripts/reader-ab/run_ab.py out.csv FILE BLOCKS PER_VARIANT REPS [MODE] [CPU] [BIN_A BIN_B]
# new vector vs reused vector (the sequence case), same binary:
MODE_B=into python3 -I scripts/reader-ab/run_ab.py out.csv $DATA/s_i16_plain.fits 6 2 26 full 12 $P95/bin/reader-ab-cand $P95/bin/reader-ab-cand
python3 -I scripts/reader-ab/summary.py out.csv   # includes the split by page class (few / many minor faults)
scripts/reader-ab/floor.sh FILE [CPU] [ROUNDS]   # cost decomposition
```

To compare the `moving` code path before and after, reverse the only product change: `git apply -R scripts/reader-ab/moving-reuse.patch`
(files: `src/detect/command.rs`, `src/detect/mod.rs`, `src/moving/frames.rs`, `src/moving/mod.rs`), build both, and run
`astrocrab moving` on the same exposures; the JSON reports must be identical once `elapsed_ms`, `steps_ms` and `generated` are removed (the `moving` integration tests also check the results).
`REF=<any revision> scripts/reader-ab/build.sh` (default `REF=HEAD`) builds the reference harness from another revision of `crabfits`.

Inputs: two synthetic 4096² files (i16 and f32 without compression, deterministic noise-and-stars images, `s_i16_plain.fits` and `s_f32_plain.fits`), written by `scripts/readers/gen_data.py` of the integrated branch (cases at its lines 125 and 137). Tests: `cargo test -p crabfits --test reading` (reuse equals new for every sample, BLANK,
BSCALE/BZERO, extremes, odd sizes 37×29, parts, wrong size, cut file) and the `moving` integration tests.

## 9. Later run at lower server load (does not replace §3 to §6)

Same harness and protocol (one vector alive, 6 blocks × 2 processes × 25 warm reads = 300 warm reads per variant, nothing discarded,
interleaved ABBA/BAAB, one fixed logical CPU), load average 14 to 15 instead of 25 to 50. Values: `reader-optimisation-data/low_load_*.csv`.
A = new vector, B = reused vector, same build.

| case | A p50 / p95 / p99 (ms) | B p50 / p95 / p99 (ms) | paired per block, p50 | p95 |
|---|--:|--:|--:|--:|
| i16 4096², CPU 12 | 17.9 / 39.1 / 43.7 | 12.0 / 13.8 / 14.8 | −29 to −67 % (6/6) | −27 to −70 % |
| f32 4096², CPU 14 | 25.4 / 37.1 / 43.4 | 17.7 / 21.4 / 22.8 | −22 to −40 % (6/6) | −27 to −51 % |
| one real WISE W2 frame, 1016² f32, CPU 12 | 1.10 / 1.57 / 1.94 | 0.94 / 1.26 / 1.49 | −3 to −23 % (6/6) | −1 to −42 % |

Caution: at this load most new vectors received huge pages (i16: 273 of 299 reads had < 3000 minor faults, p50 17.5 ms; the other 26 got
4 KiB pages, p50 39.4 ms). With huge pages the gain of reuse is about −31 % (17.5 → 12.0 ms); with 4 KiB pages it is about −70 % (§5). The gain
of reuse therefore depends on the kind of page the new vector would have received, and no single figure should be quoted. In the same run the
control "reference vs candidate, same engine code, new vector" (6 blocks, 300 reads each) gave p50 23.2 vs 21.8 ms and per-block p50 deltas
from −41 % to +24 %, which is the size of the noise in that control. Peak RSS of the reader process: 68.2 MB in all runs. The 1 ms read of one
frame is too small to say more than that the direction is the same.

## 10. The whole `astrocrab moving` command on real images: a tie, with a small RAM cost

Four real WISE W2 exposures (1016² f32, about 4 MB each), `moving` with a minor-body ephemeris of one known object, observatory code C51,
`--max-rate 100 --min-frames 4 --threads 1 --json`, default control trials. Whole process, wall time and peak RSS taken by the parent (`wait4`),
one fixed logical CPU, 10 blocks × 5 runs per variant interleaved (A B / B A), **50 runs per variant on each of two CPUs**, nothing discarded.
Load average 12 to 15. Values: `reader-optimisation-data/moving_whole_command_*.csv`. A = build before the change, B = build with the change.
Both were produced by `cargo build --release` of the same workspace profile; identical flags are **inferred** from that, they cannot be
proved from stripped binaries.

| CPU | variant | p50 ms | p95 | p99 | max | MAD | peak RSS p50 / max KiB |
|--|--|--:|--:|--:|--:|--:|--:|
| 12 | A | 532 | 608 | 642 | 658 | 36 | 18 058 / 18 296 |
| 12 | B | 530 | 647 | 659 | 668 | 40 | 18 492 / 18 720 |
| 14 | A | 509 | 648 | 686 | 690 | 25 | 17 980 / 18 312 |
| 14 | B | 515 | 640 | 698 | 741 | 27 | 18 492 / 18 756 |

* **Same results**: all 100 JSON reports per CPU are identical after removing `elapsed_ms`, `steps_ms` and `generated` (same track, measurements and
  verdicts; one candidate), and the exit code was 0 in every run. The input FITS files were checked unchanged by hash before and after.
* **Time is a tie**: p50 −0.4 % and +1.2 %; p95 goes +6 % on one CPU and −1 % on the other; per-block p50 varies from 454 to 645 ms. The
  change cannot be credited or blamed for any difference in time with this sample. The reads are a small share of a command that takes about
  half a second (detection of sources included), so a saving of a few milliseconds per frame is below the noise.
* **Cost**: peak RSS is about **+0.45 MiB (+2.4 %)** in this sample, because the pixel vector of an exposure is kept for the next one.
* The speed-up of §5 and §9 belongs to the read call in a sequence; it is **not** a speed-up of the command on these inputs.

### Memory behaviour of the kept vector: trial of the first version (superseded by the next subsection)

* On a change of size the kept vector is dropped **before** the new one is allocated (`read_file_into`), so two vectors of different sizes
  are never alive at the same time in the read, and vectors do not accumulate: at most one is kept.
* The kept vector is held in `Load`, which lives until the end of `moving::run`. The vector of the **last** exposure therefore stays alive during
  linking of tracks, comparison with ephemerides, online queries and the check animation, where it used to be freed. During `--animation` the
  frames are read again one at a time, so up to one extra image is alive. Measured on the same four frames with `--animation` (5 runs each):
  peak RSS 20.7–20.9 MB without the change, 24.7–25.2 MB with it, i.e. about +4 MiB = one 1016² f32 image. For one very large frame the extra
  memory would be the size of that frame's pixels (64 MiB for 4096² f32). This was fixed in the next subsection.

### Final version: the vector is released right after the exposures are read

`moving::run` now calls `drop(load)` right after the loop that reads the exposures, so the kept vector is freed before linking, ephemeris
comparison, online queries and the animation. Nothing else changed (`detect`, `compare`, `view` and the library are untouched; the reversible patch
`scripts/reader-ab/moving-reuse.patch` contains the whole change and `git apply -R --check` passes). A change of size needs no other control: the
kept vector is only reused when it has exactly the pixels of the next image, otherwise it is dropped before the new vector is allocated.
`cargo fmt --check` and the 15 `moving` integration tests pass.

Three builds, rotating order (each round runs A, B and C once, in the 6 permutations in turn), 60 runs per build, the same four frames, one fixed CPU,
load average 6 to 10, nothing discarded (`moving_three_builds_*.csv`). A = before the change, B = first version (vector kept to the end), C = final.

| case | build | p50 ms | p95 | p99 | max | MAD | peak RSS p50 (min to max) KiB |
|--|--|--:|--:|--:|--:|--:|--|
| no animation, CPU 12 | A | 459 | 509 | 543 | 552 | 24 | 18 116 (17 868 to 18 308) |
| | B | 451 | 521 | 543 | 544 | 23 | 18 138 (17 824 to 18 284) |
| | C | 458 | 518 | 550 | 552 | 28 | 18 180 (17 648 to 18 556) |
| `--animation`, CPU 14 | A | 2590 | 2939 | 3222 | 3240 | 136 | 20 992 (20 728 to 21 280) |
| | B | 2565 | 2932 | 3179 | 3335 | 169 | 24 518 (24 284 to 24 720) |
| | C | 2572 | 3084 | 3158 | 3211 | 172 | 21 154 (20 732 to 21 568) |

* The retention is gone: with the animation the median peak RSS is 20.66 MiB for C, 23.94 MiB for B (+3.28 MiB, about one frame) and 20.50 MiB for A (C is +0.16 MiB,
  inside the spread of A itself), from the KiB of the table.
* Time is a tie for the three builds: p50 differences are below 2 %, below the MAD (23 to 28 ms without animation, 136 to 172 ms with it); the p95 of
  C with animation is 5 % above A and B, which at 60 runs and this MAD is not distinguishable from noise. No time change can be credited or blamed.
* Without animation the three builds have the same peak (the +0.45 MiB of §10 was not repeated at this load; it is within the spread).
* Every report, without its timing fields, was identical to that of A in 356 of 356 equality checks (the other 4 of the 360 runs are not comparable:
  in the first round B and C have no value, NA, for two files); exit code 0 in all 360 runs, and the four input files kept the same hash.
* Not run again for this last change: the complete workspace tests and clippy (the previous commit had them passing; this change is one line in
  `moving`), and the release flags are inferred as before.

## Earlier results (phase 1, not from this work)

First 1-CPU round: 13.62 ms p50 / 29.92 ms p95 (32 samples), the p95 coming from a single slow round (16.1, 29.5, 13.2,
13.2 ms medians per round); the repeat gave 13.47 / 14.41 ms. Those percentiles are not used as a baseline here.
