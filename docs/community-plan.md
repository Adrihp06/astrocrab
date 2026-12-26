# Acceptance criteria and controls

The criteria each group of commands has to meet, the controls that check them and the evidence found. Every control can be
run again from this repository with the scripts named below. A criterion without evidence stays open.

## Rules for every phase

- One phase at a time, in order. A phase is closed only when all its criteria have evidence below.
- Nothing is published, deployed or installed globally, and the public version does not change, before phase 7.
- Interfaces and JSON that exist today do not change. New fields and new commands may be added; every new JSON
  carries `schema` and `version`.
- All CLI help and documentation are in English.
- Incomplete coverage never means a new object. "No coverage", "no match" and "no answer" are different results with
  different words and different exit codes in every report.
- No invented data. If the image, the date, the WCS or a service does not give a value, the report says so.
- Where a Gnuastro function is replicated, it is measured on the same input, and equivalence of the results and speed
  are both reported. No comparison is invented where no equivalent exists.
- Evidence is small and reproducible: scripts under `scripts/`, inputs under `tests/samples/` or generated from a seed.
  Heavy files (over 1 GB) are not kept in the repository.
- Scripts keep their scratch data in `~/.cache/astrocrab-work` (set `ASTROCRAB_WORK` to use another folder) and remove it at the end.

## Evidence kinds

- **format test**: the output parses and follows the format specification, checked by a parser that is not ours.
- **application test**: the named program was actually run on the output. Phase 6 keeps these two kinds apart in its
  table and never reports a format test as an application test.

## Phase 1. Integrate cutout: `identify`, reports

Criteria:

1. `astrocrab identify IMAGE --pixel X Y` states the pixel convention in `--help` (FITS: centre of the first pixel is
   1,1) and accepts `--origin 0` for zero-based input. Pixel to sky conversion is checked against the WCS round trip:
   the pixel returned by the inverse transform differs by less than 1e-6 pixel in the test images (TAN, SIP, TPV).
2. A pixel outside the image, a non-finite pixel and a pixel within the border margin give an error or a stated
   warning respectively, before any network request.
3. The command reports header facts without inventing any: date and how it was obtained, observatory strings as the
   header gives them, filter, and whether the WCS exists. No date means the Solar System sources are not asked and
   the report says so. No WCS means an error that says what is missing.
4. Local detection around the pixel returns one of `single`, `multiple`, `none`. With `single`, position, 1 sigma error
   (pixels and arcseconds), flux, S/N, width and flags are given. With `multiple` or `none`, no source is chosen: the
   sky query uses the requested pixel and the report lists every candidate.
5. The sky query reuses the logic of `look` (same sources, same verdict code). The verdict is never "new object":
   the vocabulary is the existing one (`identified`, `listed`, `uncertain`, `not_found`, `inconclusive`).
6. `--offline` asks nothing and says so; `--replay FILE` renders a saved `look --json` result without network. Both
   are marked in the report as not-asked / replayed.
7. Reports in HTML, Markdown and JSON from `identify --report PATH` and `look --report PATH` (format from the
   extension). They contain evidence, aliases (names of one object across sources), classification disagreements,
   separations (to the measured position and between members), image neighbours, source status split into
   covered / not covered / no match / no answer / not asked, and links built only from fixed patterns.
8. Safety: text from services or from the FITS header is escaped in HTML and Markdown. Tests inject `<script>`, quotes,
   Markdown links, control and bidirectional characters, and long strings; none survives as active content.
9. The optional `--cutout PNG` writes the existing cutout comparison for the same position, and its failure does not
   hide the report.
10. Tests: real FITS (`site/sky.fits`, `tests/samples/legacy_cutout.fits`, crabfits samples), synthetic FITS with a known
    injected star, no-date, wrong-WCS and merged-object cases, and network error paths, all offline. Existing tests
    still pass. `cargo clippy` and `cargo fmt --check` are clean.
11. Quality and speed: time of `identify` on a 256x256 image and on a 3072x3080 image, offline, measured with a script
    and reported (target: under 1 s and under 3 s on this machine). Peak memory reported.
12. Independent check on the published example `site/sky.fits` (256 x 256, 0.262 arcsec per pixel, no date in the
    header): `identify site/sky.fits --pixel 50 35` must find detection d6 of `astrocrab detect` (x 50.263, y 34.660,
    RA 150.1056981, Dec +2.1931705) as `single`, reproduce its centre within 0.1 pixel, report the clicked pixel and
    the measured centre as two different positions with their offset, and state that the date is missing.
13. A failed service or an empty pixel is never reported as a discovery: tests with simulated failures and an empty
    sky position check the verdict and the wording.
14. The commands to verify a build by hand, with `astrocrab` on the PATH (or `ASTROCRAB` set for the scripts).
15. Timings of any new operation that also exists in Gnuastro are compared with the equivalent Gnuastro operation on
    the same input, with the method stated. If Gnuastro is not installed or has no equivalent, the comparison is not
    made and the report says why.

Limits to state in the docs: detection is for stars and small galaxies; the measured error is statistical only;
sources closer than the search radius are not deblended; catalogue positions have their own epochs and errors; an
empty answer from a service that does not publish its footprint is not proof of absence.

Evidence: see the end of this file.

## Phase 2. `annotate`

1. Separate classes: detections, catalogue-only objects, ambiguous matches; filter by kind.
2. Label collision avoidance measured on a crowded field (no overlapping labels in the test).
3. Export PNG, SVG, CSV that Siril reads, DS9 regions that DS9 or a region parser accepts.
4. Magnitude, redshift, ellipses and confidence only when the data exist; none printed otherwise.
5. Tests on real and synthetic images; parsers of CSV and region files validate the output.

## Phase 3. `doctor`

1. Checks FITS structure, date, scale, WCS, star detection and saturation.
2. Astrometry checked against a reference catalogue: residual median, RMS, number of stars, uncertainty.
3. Reports failures and remedies, without inventing measurements when a check cannot run.
4. Healthy and damaged controls (shifted WCS, wrong scale, missing date, saturated frame) are told apart.

## Phase 4. `moving` (done, see the evidence below)

1. Detects trajectories with direction and speed in stated units, with times.
2. Separates sensor defects (fixed pixels, hot columns, repeats) from motion, with evidence.
3. Compares with ephemerides and satellites only when valid data exist.
4. Exports candidates and a check animation. Validated with injected movers and negative controls: recall and
   false-positive counts reported.

## Phase 5. `compare` (done, see the evidence below)

1. Between two FITS images, or against a survey reference.
2. Alignment, photometric scaling, PSF matching, subtraction, residual lookup.
3. Injections and negative controls; a case on a galaxy; limits stated.
4. Accuracy (injected flux recovered) and speed measured reproducibly.
5. Optional FITS cutouts (science, reference, difference) of a chosen size, for instance 63 x 63, with a manifest; they are not
   ZTF alert packages and carry no private data.

## Phase 6. Interchange

1. Siril, PixInsight, DS9, TOPCAT/VOTable, Aladin/SAMP, Gnuastro, Astropy/Python, N.I.N.A.: examples and tests.
2. A table separates "format validated" from "application run", per tool.

## Phase 7. Review and release

1. Independent review and full test run, with criteria traced to tests.
2. Comparison with Gnuastro where an equivalent exists.
3. Verifiable distribution, English documentation, short front page.
4. Deployment to astrocrab.adrihp.dev, then HTTPS, content, links, downloads and tutorial checked in production.

## Evidence

### Phase 1 (2026-12-26)

Closed on the criteria above, except where a limit is stated. Code: `src/identify/`, `src/report/`, `cutout::compare`.
Tests: `tests/identify.rs` (19, offline) and unit tests of `report`; the existing suites pass unchanged (`cargo test
--release --workspace`: 60 unit, 19 identify, 16 detect, 20 failures, 2 cutout and the others), `cargo clippy --all-targets`
and `cargo fmt --check` clean. 

| Criterion | Evidence |
|---|---|
| 1 pixel convention, round trip | `--help` and docs/identify.md state 1,1; `--origin 0` test `the_first_pixel_can_be_zero_or_one`; round trip 8e-11 pixel on `site/sky.fits` (`d6_of_the_web_image...` asserts < 1e-6) |
| 2 outside, NaN, edge | `bad_pixels_fail_before_any_work`, edge warning in `the_first_pixel_can_be_zero_or_one`; errors exit 1 before any request |
| 3 header, no date, no WCS | `a_date_in_the_header_is_used_and_said_where_from`, `a_wrong_wcs_is_refused_with_its_reason` (no WCS, ARC projection, singular CD, pole) |
| 4 single / multiple / none | `an_injected_star_is_recovered_inside_a_tenth_of_a_pixel` (known star at 100.37, 80.62 recovered within 0.1 pixel), `two_stars_in_the_search_radius_are_ambiguous`, `several_sources_are_listed...`, `a_pixel_without_a_source...`, `an_image_that_cannot_be_measured...` |
| 5 same logic as `look`, no "new object" | `identify::ask_with` calls `Engine::look` and `decide`; verdict words are the existing ones |
| 6 offline and replay | `--offline`, `--replay`; fixture `tests/samples/identify_d6_answer.json` is a real answer captured 2026-12-26; a replay of another night is marked as such (`no_catalogue_with_no_date...`) |
| 7 reports | `a_saved_answer_gives_three_reports_with_the_evidence`, `mixed_objects_are_shown_as_a_disagreement`; services split into match / no match / coverage unknown / not covered / no answer / other date / not asked |
| 8 safety | `text_from_files_and_services_never_becomes_code`, `names_that_are_not_safe_get_no_link` |
| 9 cutout | `the_cutout_is_made_and_its_failure_does_not_hide_the_report`; `cutout` tests unchanged and passing |
| 10 tests | above; real FITS `site/sky.fits`; truncated real crabfits samples degrade to `unavailable` (checked by hand) |
| 11 speed | median of 9, offline, 16 threads: 0.014 s (256 x 256), 0.014 s (1024 x 1024), 0.048 s (3072 x 3080); peak 11-12 MB. `scripts/identify_benchmark.py`; the script prints its results |
| 12 `sky.fits` d6 | `identify site/sky.fits --pixel 50 35`: single source d6 at 50.263, 34.660 (0.43 pixel = 0.11 arcsec from the pixel), RA 150.1056981, Dec +2.1931705 as `detect`; date reported missing; Solar System not asked |
| 13 failures are not discoveries | `services_that_cannot_be_reached_never_say_not_found`; by hand with the network namespace removed (`unshare -rn`): 28 services with no answer, `INCONCLUSIVE`, exit 3, in 8 s |
| 14 verify by hand | The commands under "Check by hand" below |
| 15 Gnuastro | Not applicable: `identify` replicates no Gnuastro program, and Gnuastro is not installed on this machine. No comparison was invented. The detection is that of `detect` (docs/detect.md) |

A live lookup of d6 on 2026-12-26 identified it through NED (COSMOS 1622959, class G) with Legacy, DELVE and ZTF
coincidences; SIMBAD and Gaia did not answer in that run, so the command exited with 3 and said so.

Check by hand:

```sh
B=astrocrab
$B identify site/sky.fits --pixel 50 35 --offline --report r.html --report r.md --report r.json
$B identify site/sky.fits --pixel 49 34 --origin 0 --offline --json | grep -A3 '"fits"'
$B identify site/sky.fits --pixel 50 35 --replay tests/samples/identify_d6_answer.json --json | grep -A4 '"verdict"'
$B identify site/sky.fits --pixel 50 35 --report live.html        # asks the services, needs the network
```

Limits found: the check of a live run depends on the services of the day; `--wcs-error` is an assumption until
phase 3; the cutout survey side needs the network and is not covered by offline tests.

### Phase 2 (2026-12-26)

Code: `src/annotate/` (`mod`, `catalogue`, `marks`, `layout`, `draw`, `export`), tests `tests/annotate.rs` (14) and unit
tests; docs in docs/annotate.md. Earlier phases and JSON unchanged (new `outline`/`redshift` fields are skipped when
empty). `cargo fmt`, `clippy --all-targets` clean; the suites pass, except that the timing test
`local_transits::an_update_at_the_same_time` failed twice under the full parallel run and passes alone, with
`--test-threads=1/2` and 3 times in a row (not touched by this phase).

| Criterion | Evidence |
|---|---|
| 1 classes, filter | `one_to_one_alone_and_crowded_are_told_apart`, `--type` tests: the filter applies to every output, ambiguities with candidates of another kind kept, no catalogue brightness given to a detection |
| 2 labels | layout unit tests and integration test on a crowded field: no label over another label or mark |
| 3 exports | PNG decoder, roxmltree SVG parser, DS9 syntax parser and Siril rule checks re-read every output; ring centres within 0.035 px (tolerance 0.25 pt) |
| 4 only real data | missing mag/z/size stay empty (`nan` treated as missing); half-light never drawn |
| 5 tests | independent TAN WCS, rotated field, crop, flip, overlapping neighbours, special names, catalogue-only control (`tests/samples/annotate_controls.csv`) |
| Gnuastro | `astmatch` 0.23, same tables, whole processes: equivalent pairs (443 one-to-one all in astmatch's 926; the other 483 kept as ambiguity groups) and annotate **faster at both thread counts**: 73.7 vs 121.3 ms at 16 threads and 93.4 vs 118.4 ms at one (11 runs; 25.9 / 44.3 MB at 16 threads). Originally 726.1 vs 111.7 ms. Detecting (about 150 ms inside annotate, 63 ms `detect` alone) and every mark and file (16.3 s for 300000 marks) are timed apart. docs/annotate.md, `scripts/annotate_benchmark.py`, `annotate-bench.json` (final) and `annotate-bench.original.json` |
| live | `annotate site/sky.fits`: 11 services in one cone, 239 objects, 1 did not answer in the first run and 2 in the second (Gaia HTTP 503, SIMBAD no answer): list incomplete, exit 3, said; with the network removed (`unshare -rn`): 10 of 11 failed, exit 3, no object called new |
| second pass | `--detections` (saved `detect` table), pairs-only read of a large CSV catalogue (same marks to the last column as the whole way: `a_large_catalogue_only_for_pairing_gives_what_the_whole_one_gives`), one magnitude and its band from the services that publish one (`a_magnitude_is_read_with_its_band_and_never_made_up`; Gaia TAP answered 503 on 2026-12-26, so none was read live), singular counts (`counts_are_said_in_the_singular_when_there_is_one`) |

Concurrency test: `local_transits::an_update_at_the_same_time` (tests/local_transits.rs, `tests/common/mod.rs:34`, "it was
written meanwhile") failed in 3 of the 6 runs of `cargo test --release --workspace` of 2026-12-26 and in 1 of 2 runs of
`--test local_transits` made just after a rebuild, always on the same assertion, and passed in the others and in every
run of the binary on its own: 12 of 12 whole-binary runs, 6 of 6 with `cargo test --test local_transits` later, and runs
with 16 and 40 busy loops or 2.5 GB of dirty pages being written added. It needs a writer thread to publish a second
version of a 300-row base while the reader asks 15 times, so it fails if no second version appears in those 15 reads (about
half a second). It was not reproduced on purpose, so the cause is not known; the failures followed a build, a time when
the machine has just compiled with every core. No code of the test or of the base was changed and nothing of annotate
touches them. For the final review: run it in the suite right after a rebuild, and consider making the reader wait until a
second version appears, with a time limit, instead of reading a fixed 15 times.

### Phase 3 (2026-12-26)

Code: `src/doctor/` (`mod`, `report`, `headers`, `pixels`, `astrometry`), tests `tests/doctor.rs` (21), `scripts/doctor_controls.py`,
`scripts/doctor_fuzz.py`; docs in docs/doctor.md. Earlier phases and their JSON unchanged. Two small changes outside the phase,
both explained below: `annotate` now refuses to write an export over an image (regression test in `tests/annotate.rs`), and
`annotate` re-exports its catalogue loader and service query for `doctor` to use (no behaviour change). `cargo fmt`, `clippy
--all-targets` clean; `cargo test --release --workspace` passes in full (the timing test `local_transits::an_update_at_the_same_time`
passed in this run).

| Criterion | Evidence |
|---|---|
| 1 FITS, date, scale, WCS, stars, saturation | Eight checks, each with status, measurements, evidence, remedies and limits; text and JSON (`schema astrocrab.doctor`, version 1); exit codes 0, 2, 3, 4 (1 only for a command that cannot run). A healthy control passes all eight (`a_healthy_frame_passes_every_check_and_is_not_changed`, which also checks that the image bytes are unchanged) |
| 2 astrometry against a reference | Real analysis, never the header: the reference is projected with the WCS under test and compared with compact sources measured in the pixels. Local catalogue (CSV, region JSON, annotate JSON) by default; `--online` optional. Residuals in arcseconds east and north (WCS minus reference), median, uncertainty of the median, scatter, rms, number of associations and chance expectation, every pair listed. Verified across RA = 0 (`it_works_across_ra_zero`: 359.996 to 0.004) |
| 3 failures and remedies without invented measures | Not evaluable is a status of its own and never counted as ok: too few sources (`with_too_little_data_...`), too few catalogued stars (said to say nothing about the WCS or the sky), no reference, no service answered (live run with the network removed: 7 of 7 services failed, `not_evaluable`, exit 4 only because that file has no date), no saturation level, projection not read. Remedies are conditional and tied to a finding; the only numeric one (CRPIX) is only offered for a pure shift and was applied to a copy in the test: the copy is healthy |
| 4 healthy and damaged controls | Shifted WCS, wrong scale, missing date, saturated frame, no WCS, truncated files, unrelated catalogue: all told apart from the healthy one, with the exit code (below) |

Measured on synthetic fields of 512 x 512 pixels (120 stars, 1 arcsecond pixels, noise 1, stars of 150 to 4000 times the noise)
with a WCS and a catalogue written in Python independently of the program; `scripts/doctor_controls.py` (output
`doctor-controls.json`, kept outside the repository):

| Control | Result |
|---|---|
| Shift of the header 0.2 to 60 pixels, 6 directions each (48 runs) | Found in 48 of 48; error of the recovered shift: median 0.0003 pixels, maximum 0.0006 (the stars are noiseless Gaussians). Statuses: 0.2 and 0.5 pixels ok, 1 pixel warning (exit 2), 2 pixels and more fail (exit 4) |
| Shift with a rough reference: 0.1, 0.3, 0.6 pixels of jitter; 0.3 with 12% and with 30% of the stars displaced 3 to 6 pixels (8 runs each) | Found in all; maximum error 0.02, 0.07, 0.14, 0.05 and 0.06 pixels |
| Wrong scale 0.8 to 1.2 (8 values) | All fail (exit 4); the recovered true-over-WCS ratio matches 1/k to better than 2e-6 |
| Turned WCS 0.1, 0.25, 0.5, 1, 2, 5 degrees | 0.1 warning (0.63 pixels at the corners), 0.25 to 2 degrees fail with the turn recovered to 2e-4 degrees; **5 degrees is not found** (not confirmed, warning, no correction invented): the limit of the method |
| Density: 3 to 100 stars | 3 and 5 stars not evaluable; 6 and more found the shift (2.24 pixels) |
| Faint stars, 6 to 40 and 10 to 60 times the noise | 120 of 120 associated, shift within 0.01 pixels |
| False positives: 60 unrelated catalogues (160 other random stars) | 0 confirmed, 60 of 60 "could not be confirmed" (warning); plus 12 in the test suite |
| Time of the whole process | 512 x 512 with 120 stars 15 ms; 1024 x 1024 with 300 stars 20 ms; 2048 x 2048 with 600 stars 61 ms (median of 5) |
| Damaged files: 600 runs (truncated at random places, bytes flipped, filled, keywords edited, END removed) of real files | 0 panics, 0 hangs, JSON valid in all; headers of 16 million x 16 million pixels report "no memory", not an abort |
| Gnuastro 0.23 `astfits --verify` against the integrity check, same 3 files (intact, a pixel changed, a header byte changed) | Same verdict on DATASUM and CHECKSUM in 3 of 3. This is the only function with a Gnuastro equivalent; no speed was compared (it cannot be timed apart from a run) and no other comparison was invented |

Limits found: a turn above a few degrees and a shift beyond `--search` are not recovered (said as "not confirmed"); proper motion and
catalogue epoch are not corrected; a reference is not the truth, so disagreement does not say which side is wrong; the real
services answered only partly in the live run (`site/sky.fits`, 2026-12-26: 1 of 7 services did not answer in the first, with SIMBAD
outages, and the frame holds only 4 catalogued stars, so the astrometry check was not evaluable, as it must be); the controls are
synthetic, and no real image with a known bad WCS was available to test.

Changes outside the phase:

* **`annotate` could write an export over the image it was reading.** Found while checking `doctor --report`: `annotate sky.fits
  --csv sky.fits` (and `--png`, `--svg`, `--siril`, `--ds9`, `--report`) replaced the FITS with the export; the hash of the file
  changed in the 6 of 6 runs. `identify --report`, `identify --cutout` and `cutout -o` already refuse by their extension. Now one
  shared function (`fits::refuse_over_image`) refuses, for `annotate` and `doctor`, the image itself (also through a symbolic or
  hard link), any existing file that begins as FITS and any name ending in `.fits`, `.fit`, `.fts`, `.fz` or `.gz` of those,
  before anything is read. Regression test: `annotate::no_export_can_overwrite_an_image`.
* `annotate::ask_services` and `annotate::load_catalogue` are exported (`pub use`) for `doctor`.

For the final review: `local_transits::an_update_at_the_same_time` (see phase 2) is still to be made robust; the sampling of
`doctor` on real survey images with known WCS errors (which would test the distortion and epoch limits above) was not done.

### Phase 4 (2026-12-26)

Code: `src/moving/` (`mod`, `frames`, `geometry`, `link`, `known`, `animate`, `gif`, `report`), tests `tests/moving.rs` (15) and
14 unit tests, scripts `scripts/moving_controls.py`, `scripts/moving_real_nemesis.py`, `scripts/satellite_ephemeris.py`; docs in
docs/moving.md. Earlier JSON unchanged. Controls (an 11 MB set with `EXPECTED.md`): write it again with `scripts/moving_controls.py`.

| Criterion | Evidence |
|---|---|
| 1 trajectories with direction, speed, times | Rate in arcsec/hour and minute, position angle east of north, UTC date and middle of exposure per exposure, with errors; tangent plane (RA = 0 and midnight tested); gaps, outliers, ambiguity, static objects, missing date (`--times`, flagged as supplied) |
| 2 defects vs motion | Fixed pixels, hot columns and rows by sensor position under dither, with evidence; not evaluable for aligned exposures (said, never claimed) |
| 3 known data only if valid | Ephemeris CSV with observer and class; satellite only against the same observer; no extrapolation; SkyBoT/JPL optional; SGP4/astropy generator. No identity from one coincidence or without agreement |
| 4 export, animation, validation | Candidates CSV, self-written GIF reprojected from the FITS pixels; injected movers and null fields below; real data 128 Nemesis |

Synthetic (256 x 256, sigma 1.5 px, 4 exposures, 10 seeds per cell; `moving_controls.py measure`): recall at 5, 12, 30 px per
exposure was 9 to 10 of 10 from peak S/N 6 up (30 px: 9, 9, 10, 10); at 60 px 7, 9, 9, 10; at 2 px per exposure 3 to 7 of 10
(all misses move less than 3 tolerances, as the limit says). 0 false candidates in all cells. Direction and rate within 1 px
of position at each end in 171 of 171 recovered runs (largest rate error 0.89 arcsec/h). 60 null fields: 0 candidates. 30 fields
with hot pixels and a telescope displacement: 0 hot pixels in tracks, 55 of 60 fixed pixels reported; the mover found in 24 of
30 (5 misses on a fixed star, 1 unexplained). 1024 x 1024 with 4 exposures: 0.08 s.

Real: 128 Nemesis in 4 WISE W2 frames (2019-02-02/03), `--observatory C51 --max-rate 100 --min-frames 4`: one candidate, 16.29
+- 0.02 arcsec/h, PA 67.1 +- 0.1 deg, 4 of 4 exposures, positions 0.31, 0.24, 0.25 and 0.24 arcsec from the IRSA MOST tutorial table (a nearly constant offset, mostly across the track; the scatter about the fitted line is 0.17 arcsec; the first report said "within 0.2", which was wrong), chance control 0
tracks, identity `positionally_compatible` with the tutorial positions because the table does not state its observer (`moving_real_nemesis.py`, passes). With the default max rate (1800) chance
makes about as many tracks as there are real ones (280 against 290): the report warns, and the rate must be limited. SkyBoT does
not support a spacecraft as observer and JPL SB-ident returned HTTP 400 for C51; both reported, exit 2.

Changes outside the phase:

* **crabfits did not read SIN or SIN-SIP** (the WISE projection) and `doctor`/`identify`/`annotate` refused those images. Added
  SIN and SIN-SIP (slanted SIN refused), verified against astropy to under 0.0001 arcsec (`crabfits/tests/sky.rs`, sample
  `wise_sky.fits`, header only).
* `tests/doctor.rs` "unsupported projection" used SIN, now supported; it uses ARC (still refused). Wording in
  `docs/identify.md`, `docs/doctor.md`, `src/doctor/headers.rs` updated.

Limits for the review: slow movers (< 3 tolerances), movers over a bright star, no curvature or trailing, services do not
cover spacecraft observers; the real validation is one asteroid in one survey, and the satellite route is validated on
simulated frames and a real ISS TLE ephemeris only.

Corrections to phase 4 (2026-12-26, after review):

* **Angular agreement with the IRSA table** was reported as under 0.2 arcsec. The measured differences are 0.313, 0.240, 0.246
  and 0.238 arcsec; the 0.17 is the scatter of the points about the fitted line, a different quantity. `position_error_arcsec`
  (0.001) is only the formal centroid error and is not the accuracy. Report, docs and the script's check (now 0.5 arcsec) say so.
* **"6057 of the pointings"** (4 real exposures; 524 in the dither control) counted pairs of (source, exposure), not pointings.
  It now counts pairs of exposures: "6 of the 6 pairs of exposures point far enough apart (more than 3.0 px, up to 763.2 px)",
  with `pairs_of_exposures_apart`, `pairs_of_exposures` and `largest_pointing_difference_px` in the JSON. Test: the dither case.
* **`# observer: unknown` gave `matched`** while saying the observers differ. There are now two statuses: `matched` needs the
  ephemeris to state the same observer as the image; otherwise `positionally_compatible`, and the text says it is not a
  confirmation. Tests cover `unknown` and `geocentre` minor bodies. The text names the supplied file and its own `# source:` line,
  and says the program cannot tell published from simulated data (it no longer says "published data").
* `--site` and `--observatory` are mutually exclusive (refused, tested); a header without `EXPTIME` says the middle of the
  exposure is not known. A missing exposure that had a nearby detection now says what became of that source (the satellite
  control, exposure 2: it lay over a fixed star).
* The docs listed an observer `space:NAME` that the CSV does not accept; removed.

### Phase 5 (2026-12-26)

Code: `src/compare/` (`mod`, `frame`, `warp`, `align`, `conv`, `psfmatch`, `psf`, `mesh`, `diff`, `analysis`, `checks`, `assoc`,
`inject`, `stamps`, `fitsout`, `remote`, `report`, `par`), tests `tests/compare.rs` (14, with their own generator of the sky),
scripts `compare_examples.py`, `compare_validate.py`, `compare_benchmark.py`, `compare_gnuastro.py`, `compare_real_nemesis.py`;
docs in docs/compare.md. Earlier JSON unchanged. A repeatable example set with `EXPECTED.md` (pairs, a catalogue and 30 null
pairs): write it with `scripts/compare_examples.py OUTDIR`, then run `astrocrab compare science.fits reference.fits`
in that folder.

| Criterion | Evidence |
|---|---|
| 1 two files or a survey | `compare A.fits B.fits` and `--survey legacy|panstarrs|decaps|auto` with `--band`, using the cutout support; a survey that does not answer is exit 3, one with no data exit 4, and the covered footprint is explained when it does not reach the whole image |
| 2 alignment, scale, PSF, subtraction, lookup | Star-offset registration (polynomial order chosen, WCS offset reported), Lanczos-3 resampling, kernel fitted on stars (a quarter held out), joint flux scale and background fit, propagated variance with a measured systematic fraction, matched filter calibrated on the difference itself, catalogue association (`--catalogue`, `--online`) that never removes a residual |
| 3 injections, controls, galaxy, limits | `--inject`, `--inject-random`; negative control with the Gaussian-noise expectation; test: a 9000-count transient 3 arcsec from a galaxy centre, with different sky, scale, PSF and pointing, is measured (flux within 4 sigma) at its place, flagged `on_reference_source`, listed with the host, and the same residual is there without the catalogue |
| 4 accuracy and speed | Below |
| 5 cutouts | `--stamps 63` (odd, 15 to 255), `stamps/manifest.json` (`astrocrab.compare.stamps` v1: units, times, scale and PSF, noise, masks, SHA-256, provenance, statement that they are not ZTF alert packages), tested; no private data |

Measured (all simulated pairs by `compare_examples.py`, Gaussian stars and galaxies, white noise; truth written by the script):

* **Completeness and contamination** (`compare_validate.py`, 30 independent null pairs of 256 x 256 with different seeing, sky,
  noise, scale and pointing; 12 random fake stars each at S/N 3 to 60; threshold 5 sigma): 360 injected, 295 recovered. By S/N
  (the program's own estimate of the injected peak): below 5: 9 of 61; 5 to 7: 29 of 37; 7 to 10: 36 of 36; 10 to 20: 84 of 85;
  20 to 50: 118 of 122; over 50: 19 of 19. Recovered over injected flux: median 1.0005. Spurious residuals in the injected runs: 0.
  Contamination of the 30 null pairs: 1 positive and 0 negative residuals in 30 pairs (the one positive, 5.5 sigma, lies on a reference
  source and is flagged `on_reference_source`). Median 0.21 s per run.
* **Quoted errors** (test `the_quoted_error_is_the_size_of_the_real_error`, 8 noise realisations, 16 injected stars): the rms of
  (found - true) / quoted error is within 0.5 to 1.8; the example run gave a pull scatter of 1.3 on 14 stars.
* **Different from the identical pair, real data.** Two WISE W2 exposures of 2019-02-02 (02663r141 against 02659r140; the second
  was taken 3 hours earlier, the pointings differ by 127 and 358 pixels so 44% of the pixels overlap and 5% are NaN, scattered
  inside stars too): `compare_real_nemesis.py` passes. The strongest positive residual is 64596 +- 28 counts, 0.27 arcsec from
  the position of 128 Nemesis in the IRSA tutorial table, and is the same candidate that `moving` found in Phase 4 (773.11,
  459.44 against 773.112, 459.431); it is not flagged as on a reference source. The asteroid in the reference leaves a
  negative residual of -1260 +- 262 counts (-4.8 sigma) 7 arcsec from the tabulated position, flagged `dipole_pattern` and
  `on_reference_source`: it is that weak because the noise at a bright reference source includes the measured systematic
  fraction (0.33 here), and its place is displaced by the dipole. The pair is degraded (exit 2): partial overlap, PSF varying 14%
  across the field, flux scale changing 18% over the field. The identical real pair gives 0 residuals, exit 2 and
  `same_exposure_suspected`. The same WISE frame against Pan-STARRS (`--survey auto`) is refused (exit 4): W2 (4618 nm) against
  band y (962 nm) are different bands.
* **Survey reference.** `site/sky.fits` against `--survey legacy`: the survey cutout is the same data as the file, the noise of
  the difference is 0.00 of what two images would leave, and the report says so: `same_exposure_suspected`, adequacy poor, no
  sensitivity claim. Against Pan-STARRS r the survey answered but only 3 clean stars were found in the reference, and the pair is
  rejected with its cause (registration_failed), not compared.
* **Speed** (`compare_benchmark.py`, 16 CPUs, 5 runs, wall time of the whole command, noise plus stars with different seeing,
  sky and scale): 512 x 512: 0.42 s, 50 MB; 1024 x 1024: 0.69 s (0.66 to 0.71), 133 MB; 2048 x 2048: 1.91 s (1.85 to 1.98),
  429 MB. The slowest steps at 2048 are the measurement of the residuals (0.58 s), scale and background (0.42 s) and the kernel
  (0.24 s).
* **Against Gnuastro 0.23** (`compare_gnuastro.py`). Only one step has an equivalent: the Gaussian convolution (our `blur`, a
  separable 3.5-sigma kernel) against `astconvolve` with the same 2-D kernel. Same input, same kernel: the results differ by at most
  2.0e-7 of the brightest pixel (1024 x 1024) and 1.4e-7 (3072 x 3072), over the interior (Gnuastro corrects the edges, we leave
  them without data). Time (ours: compute only, best of 5; Gnuastro: the whole command with reading and writing, whose fixed
  cost on a 32 x 32 image is 0.02 s): 1024 x 1024 with 4 threads 0.026 s against 0.75 s (spatial) and 0.18 s (frequency); 1
  thread 0.084 s against 0.77 s and 0.44 s; 3072 x 3072 with 4 threads 0.32 s against 6.4 s and 19.4 s; 1 thread 0.98 s against
  6.8 s and 67 s. The Lanczos resampling is not equivalent to `astwarp` (which integrates over pixel areas) and there is no
  Gnuastro equivalent of the kernel fit, the noise propagation or the matched filter, so none is claimed.

Fixes to the request after the first review (2026-12-26):

* The same exposure no longer comes out "good": the difference noise is far under two independent images, `same_exposure_suspected`
  (exit 2), adequacy `poor`, `sensitivity.valid = false`, and the text says that depth and change in time are not tested.
* Negative residuals are described as the control for noise and subtraction artefacts **and** possibly sources that faded or moved
  away, not "only noise".
* "1 sources injected" and "1 stars in common" are now singular (tested: "1 fake source", "1 source injected").
* `--same-band` with filters that the headers say differ no longer silences it: status `declared_against_headers`, warning
  `band_declared_against_headers`, exit 2 (tested).

Changes outside the phase (no behaviour change; the tests of earlier phases pass unchanged): `cutout::survey` gains
`Reference`, `reference()` and `largest_side()` and `pub(crate)` on `cutout::filter`/`survey`; `moving::frames::header_time` and
the module are `pub(crate)` (compare reads the WISE date with it).

Limits for the review: one kernel for the whole image (a varying PSF is warned about, not corrected), alignment polynomials of
order up to 2, no colour terms, residuals over bright stars are measurements flagged as on a reference source and are not
removed; the significance is calibrated with the scatter of the difference and is not a probability; real validation is one WISE
pair plus the survey cases above; the stars of the tests are Gaussians; the survey reference is one request around the middle of
the image; Pan-STARRS through hips2fits was not usable at COSMOS in this run (few stars), and Legacy has no data at the WISE
field; the known flaky test `local_transits::an_update_at_the_same_time` (earlier phase) was not seen in this run.

### Phase 6, part 6A (2026-12-26): interchange and the click in DS9

Code: `src/annotate/interchange.rs` (typed VOTable 1.4, ECSV, Gnuastro text from one column spec), `src/samp.rs` (`astrocrab samp`),
`src/ds9.rs` (`identify --ds9`), DS9 regions with image size and part. Examples: `examples/interchange/` (PixInsight script, N.I.N.A.
scripts, Python helper). Guide: `docs/interchange.md`, with the table "format validated" against "application run" for each tool. The
native viewer and the interactive HTML are not built here (a later step).

Tests, all in this run: `cargo test --release` (all suites pass, 16 in `tests/interchange.rs`), `cargo clippy --release --all-targets`
and `cargo fmt` clean. Applications really run (Xvfb, official Debian packages extracted without privileges into `~/.cache`, removed
afterwards): DS9 8.6 + XPA, 32/32 (`scripts/interchange_ds9.py`: click, frame/file/HDU changes, block, Escape, two viewers, paths with
spaces, XPA errors, a hostile name); Astropy 8.0.3 as hub and receiver, 19/19 (`scripts/interchange_samp.py`); TOPCAT 4.10.3 and Aladin
12.060 receiving `samp table` (`scripts/interchange_topcat.sh`); `asttable` of Gnuastro 0.23 reading our text and `astrocrab batch` reading
its text and FITS output back, 9/9 (`scripts/interchange_gnuastro.py`); a headless Chromium dump of the DOM of the d6 report. Only format
tests: Siril (`show -list` is GUI-only and was not executed; the GUI did load `sky.fits`), PixInsight (script geometry tested with a node mock;
the PJSR calls never ran), N.I.N.A. (script logic only; the instruction's arguments are not documented and none is assumed), STILTS as a
stand-in for the TOPCAT table loader, Aladin `samp image` (the image loaded, the hub timed out at 30 s and the result is `no_reply`).

Real data: `identify` on `site/sky.fits` pixel 50,35 by a real click in DS9 gave 50.26, 34.66 (the detection d6). The NED objects COSMOS
1622959 (0.15") and 1622958 (1.42") stay two objects in the report: services that list two entries are never read as one galaxy, and no alias
is shown with "=".

Adjusted in an earlier phase for a real problem (regression tests added): the host-galaxy ranking (`src/host.rs`) merged entries of the
same service by position (NED 1622958 and 1622959 came out as one galaxy through Legacy, and the report said "No competing galaxy" while
another galaxy held the position). Now an entry of one service is never merged with another of the same service, the host keeps its
alternatives (`alternatives`, `merged_from`), a host with another galaxy inside its extent is "not sure", and the report separates
*preferred by geometry* from a physical identification, with each alternative's separation. An answer saved by an older version
(no `alternatives` field) is replayed as "saved association, not verified in this version", never vouched for, and the file is not changed.
Tests: `an_old_saved_pairing_is_not_vouched_for_and_the_file_is_not_touched`, `an_alternative_inside_its_own_extent_is_shown_...`,
`an_isolated_reliable_host_is_still_said_to_be_alone` and the unit tests of `host`. The criterion for an isolated reliable host did not change.

Limits: DS9 cannot open paths with `;`, `[`, `{` or `"`; after a cancelled click DS9 waits for one click or key; DS9 asked for FK5 on a header
with no RADESYS differs by 0.02"; Gnuastro text is ASCII (accents become `?`); the SAMP code supports the Standard Profile on this computer only; the
TOPCAT and Aladin tests ran under Xvfb and were looked at in one screenshot each, not interacted with beyond SAMP.

### Phase 6, part 6B (2026-12-26): `astrocrab view`, the light interactive page

Code: `src/view/` (`mod.rs` command and output safety, `grid.rs` checked sky grid, `merge.rs` saved point reports, `page.rs` document and
policy, `page.html`, `page.css`, `page.js`, `png.rs`); `annotate` gains `analyse()`/`options_from()` so that `view` calls the same
detection and pairing and no mathematics is copied; `report::links` is `pub(crate)`; `Cargo.toml` only stops excluding `assets/logo.svg`
(the page embeds the logo of the repository). Guide: `docs/view.md`. The visual reference is a mock-up (logo, white and navy,
orange highlight, large image, clean source card, one row per catalogue, instrument measurements apart), applied to real data; the native
viewer of the other plan is not built.

Decisions: the page is made offline and never makes a request (policy `default-src 'none'`, script and style by hash); `--catalogue` for
saved answers, `--online` asks the field once like `annotate`; the sky position of a pixel with no source comes from a grid computed by the
WCS and verified to 0.02 pixel before it is written (otherwise "not computed"), not from a second WCS in JavaScript; a saved
`identify --report` is joined to its source only after checks of image checksum, detection, pixel and sky position, takes records and
per-service coverage and never the host, verdict, aliases or measurement; the page opens a browser only with a display and not in CI; the
inputs are never written over; the pixel is told apart from the centroid and several candidates are listed, not chosen.

Evidence, all in this run: `cargo test --release --no-fail-fast` (all suites pass; 11 new in `tests/view.rs`, 11 unit tests in `src/view`; the known flaky `local_transits::an_update_at_the_same_time` failed once in a first run and passed when repeated), `cargo clippy
--release --all-targets` and `cargo fmt` clean. A real Chromium (headless shell, `scripts/view-browser-check.cjs`): 75/75 with the
repository's inputs and 81/81 with the saved local files (field catalogue of the COSMOS image and the `identify` report of d6), including
zero requests, the policy refusing a fetch and an image, edge pixels 1,1 / 256,256 / 1,256 / 256,1, 8 clicks at the pixel boundaries at
zoom 108, click after wheel zoom and drag, the sky of empty pixels against `identify` (at most 0.002 arcsecond, the six decimals shown),
keyboard Tab, arrows, Enter, `[` `]`, `/`, copy to the clipboard and the copied command run for real (d31 found at 141.038, 133.967), a
phone with touch and pinch, hostile names as text (no element, no script, no dialog, a file name with `$(touch pwned)` ran nothing), the
network down, two fields of 15 and 20 megapixels (79 and 80 DOM nodes). Real data: d6 at 50.263, 34.660 with RA/Dec of `identify`; NED
COSMOS 1622959 0.15" and COSMOS 1622958 1.42" as two rows, Legacy 0.08" and DELVE 0.15" apart, SIMBAD "no answer" visible; d31 at
141.038, 133.967 with WISEA J100023.79+021201.3 at 0.006" (0.0064" recomputed independently from the catalogue file); both saved reports
of d6 (the report of the day and `d6-live.json` of the last implementation, which adds the two SIMBAD CANDELS rows) joined as two
blocks. `--online` was run on the field twice (618 objects in 22 s, then 341 marks in 13 s: the live services answer differently each time; all answered). Numbers: page 0.67 MB and 0.02 s
for the published image; 20.8 MB and 1.1 s for 3900 x 3900 with 8700 sources; 8.6 MB and 0.6 s for 4500 x 4500 in 2 x 2 blocks; binary
17,779,952 to 18,019,440 bytes (+239,488, +1.3%), no new dependency. No function of Gnuastro is replicated here, so no comparison was made.

Limits for the review: the picture is shown at the file's resolution up to 16 megapixels and in blocks beyond (page about 1.4 bytes for
each pixel of a noisy picture); pixel values are kept only up to 1 megapixel; the sky of a pixel is interpolated (a strongly distorted WCS or
a pole gives no grid); a tap on a phone covers a finger's width, so crowded marks give a list; there is no pixel-level tool of the native viewer
(distance, profiles, projects); not tested in Firefox or Safari (Chromium only; the code avoids `ctx.filter`); `identify` has no `--part`, so
the copied command is offered for the default part only; the association of host galaxies in `look`/`identify` is left to the final phase.

#### Part 6B, second pass (2026-12-26): the page's visual hierarchy

After seeing the first page: 166 symbols and dozens of labels covered the field, the phone had a stray "Labels" line,
and half of the panel was empty at start. Changed in `page.html`, `page.css`, `page.js` only (no change to the data or to any JSON):
layers off at start with the lens, the selection and tap candidates drawn on demand (clicks still consider every mark, so nothing is picked
silently); controls moved to one bar over the image with a Marks menu (one row on a phone); the start panel is a windowed, keyboard-
and click-driven list of names, matches and S/N; a single `--identify` answer opens selected; a "← List" button; the source card shows
catalogue rows above the fold, with a small copy button and the command (both pixel variants) in a collapsed block; repeated paragraphs
removed, scientific warnings kept (incomplete catalogue, "position coincidence only", no zero point, edge, nothing detected is not nothing there).
Evidence: `scripts/view-browser-check.cjs` 105/105 in Chromium with the local files (100/100 with the repository inputs), the old flows kept and new ones for the clear start
(marks under 1% of the canvas), lens, menu, list keys, back, single answer, phone controls and no horizontal scroll. Captures are not versioned. Limit unchanged:
Chromium only.
