# `annotate`: label a whole image

```sh
astrocrab annotate m101.fits                       # table of every mark, no files
astrocrab annotate m101.fits --type galaxy --png m.png --svg m.svg --siril m.csv --ds9 m.reg --csv m.full.csv
astrocrab annotate m101.fits --offline --catalogue saved.csv    # no network at all
astrocrab annotate m101.fits --offline --catalogue field.json --report marks.json --csv marks.csv
astrocrab annotate m101.fits --report r.json; astrocrab annotate m101.fits --catalogue r.json   # replay
```

The image needs a WCS (TAN, SIP or TPV, via `crabfits`). The first pixel is 1,1 (FITS), `y` grows upwards.

## What it does

1. Detects every source in the full image with the same code and names (`d1`, `d2`, ...) as `astrocrab detect`.
2. Asks the services **once** for one cone covering the (cropped) field (at most 7200"), not once per source. With
   `--catalogue FILE` (region, annotate or field JSON, or a CSV) it uses the local rows unless you also request
   `--online`. With `--offline` it sends no requests. Supplying a local catalogue still enables matching.
3. Pairs detections with catalogue objects inside the match radius (default max(3 px, 2 x WCS error); `--wcs-error`
   0.5" is an assumption, state your own). Groups are built by transitive closeness:
   * one detection and one catalogue row give a **match**
   * several of either give an **ambiguous** group with diamond marks and no chosen match
   * a detection alone: **detection** (measured, may be a source with no catalogue entry, never "new");
   * a catalogue object alone: **catalogue-only** (a published position, with no detected source at it).
4. Lays labels out (rings around the mark, never over another label or mark), draws and exports.

Confidence is arithmetic, not a classifier: `sigma = sep / sqrt(det_err² + wcs_err² + cat_err²)` and the chance
probability `1 - exp(-n pi sep²)` from the catalogue density (only with at least 10 catalogue objects). high:
sigma <= 3 and chance <= 0.05; moderate: sigma <= 3 otherwise; low: the rest. There is no machine learning. Absence of
coverage or of a residual never means a discovery; an incomplete service list is said and the exit code is 3.

## Reading several lists offline

Use a [field report or saved field catalogue](field.md) to bring several lists into a single annotation.
The annotation recomputes pairings for this image. It retains separate local rows even when their names
and positions coincide. A repeated row in your own list also counts twice. Density and chance estimates count
rows and can change if lists overlap. Remove accidental duplicates before interpreting those estimates.

For example, one detection can have two catalogue rows named Twin at the same coordinates, with B and J
magnitudes from different surveys. The annotation shows three marks in one ambiguity group and reports
**2 rows at 1 position**. The detection keeps its measured flux. Both catalogue magnitudes stay on their
own rows. If their coordinates differ, the group reports **2 rows at 2 positions**. These are counts of
exact coordinate pairs at the comparison epoch. Measurement scatter can produce different positions for
the same physical object. Use `field` to examine positional groups, per-service neighbours and shared rows.

The annotation JSON keeps the earlier field, service status and selection details under
`catalogue.summary.saved`. Coverage there describes the original search. The annotation does not certify
coverage for a new frame or crop. Top-level `catalogue.complete` is null for local coverage of unknown
completeness. Known service failures, partial or truncated responses and missing epochs for moving
rows set it to false and produce exit code 3. A reference sample from `field --save-stars` omits
other available catalogue rows by design. Keep the original field JSON for raw columns and metadata.

## Filters

`--type galaxy,star,transient` (repeatable) filters the **marks in every output**: catalogue objects of those kinds,
detections whose unique match is of that kind, and whole ambiguity groups where any member is of that kind. Unmatched
detections are hidden (their count is `marks_not_shown_because_of_the_type_filter`). Pairing still uses all kinds so
a galaxy is not paired with a star it is not. `--show detections|catalogue|ambiguous`, `--threshold`, `--min-size`,
`--crop X0 Y0 X1 Y1`, `--limit` (table rows, 40), `--labels` (most labels drawn, 300), `--mark-scale`.

## Outputs

* **PNG** at native x zoom pixels (auto about 900 wide, 1..8), anti-aliased rings, y flipped. The centre of FITS pixel
  (x, y) is at ((x-x0) zoom, (y1-y) zoom). Built-in 5x7 uppercase ASCII font: other signs are drawn as a box (the SVG
  and the CSVs keep the exact text).
* **SVG** in the same coordinates with the PNG embedded (up to 3 MP), text as real `<text>`, XML-escaped.
* **Full CSV** (`--csv`) includes mark geometry, measurements and association details. Unknown values are empty.
  For a unique match, `match_sources`, `match_ra`, `match_dec`, `match_error_arcsec`, `match_redshift_source`
  and `match_mag_source` describe the catalogue counterpart. The unprefixed coordinates belong to the mark.
  For an ambiguity, join marks by `group` and distinguish measured and catalogue rows using `position_basis`.
  Check `group_catalogue_rows` and `group_catalogue_positions` alongside `catalogue_sources`.
  For a catalogue mark, `catalogue_band` and `catalogue_mag_source` identify the published magnitude.
  The field catalogue keys are `field_record_id`, `field_service_id` and `field_row`.
  `classification_reliable` describes the catalogue classification when supplied, independently of match confidence.
* **Siril CSV** (`--siril`): `ra,dec,name,diameter,mag,type`, decimal degrees, no comments, header row. For a matched
  detection `diameter`, `mag` are the **catalogue's** (and only if published); the type reads
  `detection ~ galaxy (high)`. Measured magnitude is written only for a detection alone, and only with a zero point.
  A detection never receives a catalogue brightness as its own.
* **DS9 regions** (`--ds9`): `image` coordinates, circle / ellipse / box / polygon, text in braces (`{}` and `;`
  replaced), tags `detection`, `catalogue`, `ambiguous`.
* **JSON** report `astrocrab.annotate` version 1 keeps the catalogue rows inside the area for reuse with
  `--catalogue`. Field identifiers appear in `field_origin` on a catalogue mark or its unique `catalogue_match`.
  The `ambiguity` object records `catalogue_rows` and `catalogue_positions` for the group. Repeated names are
  possible. Use group and record identifiers to associate marks. The terminal and `counts.displayed_detections`
  include measured marks in ambiguous groups. The older `counts.detections` counts the detection class alone.

## Glyphs

Detection: circle or ellipse of the measured FWHM (ellipse if ellipticity >= 0.05). Unique match with confidence above
low and a published diameter: that outline at the measured centre. Catalogue-only with a published diameter at least
6 screen px: an ellipse, else a square. Ambiguous: diamond. Half-light radii are **not** drawn (it would need an
assumed factor). Colours: green, orange, magenta; marks are fixed in screen px, image-tied ones in native px.

## Limits

* Services give positions, kind and, when they publish them, size, z and one magnitude in one band (see below). Magnitudes
  also come from `--catalogue` files that have them, or are measured with a zero point; the three are never mixed.
* The WCS error is an assumption. Detection errors are the detector's. A match is an association, not an identity.
* Type comes from the cited catalogues, not from this tool; a "galaxy" label is their attribution.
* Dense fields: 300 000 catalogue objects, every one drawn and written to all the files, take 15-20 s (writing dominates); labels beyond `--labels`
  are dropped from the picture but not from the tables.
* Which application really read which file is in docs/interchange.md: DS9 did; Siril loaded the image but `show -list` was not run.

## Saved detections, large catalogues and magnitudes from services

* `--detections FILE` uses the table that `astrocrab detect IMAGE` wrote instead of measuring again. It must have every
  column of that table (`name, ra, dec, x, y, error_pixels, flux, flux_error, snr, fwhm_pixels, ellipticity, angle`; `mag`,
  `mag_error` and `flags` may be empty); a missing column or a text where a number goes is an error that says which. The
  image is still read for its WCS, and its pixels only when a picture or the catalogue-only marks need them. The file is
  taken to be of this image: it is said in the notes, and `--threshold` and `--min-size` then do nothing. The table keeps
  3 decimals of a pixel and 7 of a degree, so positions differ from a new measurement by less than 0.001 pixel; the marks,
  their names and their pairings are the same (test `saved_detections_give_the_same_marks_as_measuring_them_again`).
* A CSV `--catalogue` with `--show detection,ambiguous` (no `catalogue` class) and no JSON report is not made into
  300000 objects. Every row is checked as always (same refusals, same count), its place in the sky is kept, the file is
  sorted by position with every row retained, and only the rows within the matching radius of a detection are made
  into objects. The number of catalogue objects in the image and out of it, which sets the chance of a coincidence, is
  that of the whole file. The marks are the same, to the last column, as with the whole catalogue (test
  `a_large_catalogue_only_for_pairing_gives_what_the_whole_one_gives`). Whatever needs every object (the catalogue-only
  marks, `--type`, `--report`, `--format json`, services) takes the whole way.
* Services: the ones that publish a magnitude in a column of the table that is asked for give it with its band and its
  service: Gaia (G), Gaia in VizieR (G), 2MASS (J), AllWISE (W1), Pan-STARRS (r), SDSS (r), SkyMapper (r). A magnitude is
  one band only, the one named in the configuration of the service (`magnitude = { column, band }` in `sources/*.toml`), is
  the first service's if the live query combines two answers, and is never mixed with a measured magnitude. A saved
  field catalogue retains its separate records. An answer that does not have the
  column, or has it in another unit, is read as before, with no magnitude. At the time of writing, of those only Gaia and
  Gaia in VizieR are asked by `annotate` (the others only identify when asked elsewhere), and the Gaia TAP server was
  answering `HTTP 503`, so no magnitude was read from a live service in the run of 2026-12-26; the reading is tested
  on the recorded answer of Gaia (`a_magnitude_is_read_with_its_band_and_never_made_up`) and in the replay of a region JSON.
  SIMBAD, NED, Legacy, DELVE, ZTF and the rest publish none through the columns that Astrocrab reads.

## Gnuastro comparison

Equivalent function: `astmatch` (0.23, from the official Debian package unpacked in the cache, nothing installed). The
script is `scripts/annotate_benchmark.py`; the original and final measurements are kept, and the numbers below are the
medians of its runs.

**What is compared.** The same two tables read and paired by each program, whole processes timed from outside (start, read,
pair, write), the same number of threads for both, peak memory by `wait4`: 1055 detections of a 3072 x 3080 image
(saved by `detect`) and 300000 catalogue objects, of which 757 are jittered copies of detections and the rest random.
Aperture 1". astmatch gets the two text tables with Gnuastro's column headers and writes the pairs; annotate gets
`IMAGE --detections det.csv --catalogue cat.csv --match-radius 1 --show detection,ambiguous --csv pairs.csv`. Inherent to
annotate and inside its time: it reads the FITS header, builds the projection and places every catalogue object in the
image (astmatch uses no WCS). The benchmarked version wrote 54 columns. The current CSV appends provenance fields.
These operations were timed separately.

| What | Time |
|---|---|
| annotate measuring the detections itself instead of reading them | 133-163 ms |
| `detect` alone, whole process | 62 ms |
| annotate with every catalogue-only mark and PNG, SVG, CSV, Siril, DS9 and JSON written | 15-20 s (300000 marks) |

**Results are equivalent.** All 443 one-to-one pairs of annotate are pairs of astmatch (none only in annotate); the other 483
pairs of astmatch are kept by annotate as marks of an ambiguity group that holds both members (annotate refuses to choose
among several candidates; astmatch lists each).

**Speed** (final measurement: 11 runs after a warm-up, medians of whole processes, `annotate-bench.json`; the original
measurement before this work is kept in `annotate-bench.original.json`):

| | astmatch | annotate | peak memory (astmatch / annotate) |
|---|---|---|---|
| original (the whole catalogue made into objects; only the read and pairing steps of annotate) | 111.7 ms | 726.1 ms | |
| 16 threads (both use all by default) | 121.3 ms (min 116.3) | **73.7 ms** (min 64.1) | 25.9 / 44.3 MB |
| 1 thread (`--threads 1`, `--numthreads=1`) | 118.4 ms (min 111.4) | **93.4 ms** (min 86.4) | 23.4 / 37.8 MB |

Earlier runs of the same script on the same tables, on a busier machine, gave 107.7 vs 78.9 ms and 122.0 vs 99.0 ms at 16
threads, and 110-121 vs 138-169 ms at one thread before the last changes: the numbers move by 10-20% with the load of the
machine, the order does not. Equivalent results and faster at both, by 39% and 21%. The default way of annotating a field
(every catalogue-only mark drawn and written) is not what is compared and takes 16.3 s for 300000 marks.

**Risk and cost in dense fields.** The pairs-only path keeps in memory the positions of the whole catalogue (about 100
bytes each) and the text of the file, and the marks of what is near a detection; its cost grows with the catalogue
(about 0.2 ms per 1000 rows with all threads and 0.25 ms with one) and, per detection, with the objects inside its
declination band (the search runs through the rows whose declination is within the radius of a detection, and measures on
the sphere only those whose right ascension can be near; a field of 300000 objects in 0.3 degrees has about 540 rows per
detection and per arcsecond of radius). A very dense field with a wide radius, or thousands of detections, makes that band
longer: it is a linear pass and not a quadratic one, but it is the cost to watch. A field with every catalogue-only mark
drawn costs memory and time in proportion to the number of marks (130 MB and 0.7 s for the 3072 x 3080 image with its
72 detections and all exports; 300000 marks take 16 s and must be filtered with `--type`, `--show` or `--crop`).

What changed: the catalogue rows are read in parallel as positions only (with a faster reading of plain decimals, which is
exactly what `str::parse` gives: tested bit by bit); sorting works directly on those positions. Local input now keeps repeated rows.
Then the objects near a detection are found by declination and right ascension, conservatively (a right ascension is only
discarded if it is too far at the declination that makes it shortest, so the poles and RA = 0 keep everything that could be
near) and then measured on the sphere as the pairing does, so no distance is guessed; only those rows are made into
objects; the checksums, the copy of the image and the JSON are made only when asked for. The tests compare the result
with the whole way, to the last column, in fields at RA = 0, across RA = 360, at declination 89.99 and over both poles,
and the search with a search of every pair (`what_is_near_a_detection_is_found_at_ra_zero_and_at_the_poles`).
