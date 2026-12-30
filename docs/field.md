# Whole-field catalogue evidence

`astrocrab field` measures a science image and lists every catalogue row within a search radius of each measured position. It keeps records from different services separate, including different names and photometry at nearly the same coordinates.

For the same workflow in a window, open [Field](view-native.md) with **G**. For a missing or unreliable WCS, first [solve the plate](solve.md). When a new solution is available, pass `--solution solution.json` with its newly written FITS. The command checks the calibration against that plane and flags extrapolated detections.

## Try it offline

From the repository root, with the bundled FITS and control catalogue, run

```sh
astrocrab field site/sky.fits --threads 1 --offline \
  --catalogue tests/samples/annotate_controls.csv \
  --report field.json --save-catalogue rows.json --csv pairs.csv
```

This example has 72 detections. Two have a control record nearby, 70 lack a match in the supplied file, and one control record falls on the frame without a detection. The control file is synthetic. Omitting `--catalogue` here gives zero responses and 72 unobserved detections. **A missing match never establishes a discovery.**

The image needs an invertible WCS. Set `--part` to an HDU number from zero and `--plane` to a plane from one, with axis 3 changing fastest. Detection reads the complete science plane into memory. For a very large mosaic allow room for the original plane and the detection buffers. The desktop viewer's region preview does not supply these measurements.

The default detection threshold is 5 with a minimum of 3 connected pixels. Adjust them with `--threshold` and `--min-size`. The match radius defaults to the larger of three central pixel pitches and twice `--wcs-error` (0.5 arcsec by default). Override it with `--match-radius` in arcseconds, from 0.01 to 600. Changing the assumed WCS uncertainty is not an astrometric correction.

## Query once and reuse

By default no service is contacted. Only `--online` starts the service batch. The position and size of the field are sent to the configured catalogues. Images and detection lists stay local. The command uses one cone per primary stationary catalogue, with no follow-up query per detection. The cone contains the measured positions and samples of the WCS perimeter, plus the matching margin. The online radius limit is 7200 arcseconds (2 degrees). Larger areas need local data or a smaller field. Solar System searches depend on observation time and lie outside this command.

```sh
astrocrab field image.fits --online --report first.json \
  --save-catalogue survey.json --save-stars references.json
astrocrab field solved.fits --offline --catalogue survey.json \
  --report checked.json --csv checked.csv
```

For an unsolved image, obtain a catalogue using approximate coordinates and a radius in arcseconds. Allow for pointing error and the distance to the corners. This form takes no FITS file. It makes no detections and does not assert a solution.

```sh
astrocrab field --online --centre 150.1,2.2 --radius 300 \
  --save-catalogue cone.json --save-stars reference-stars.json
```

Every output path must be new. A successful command returns 0. A usable report with failed or truncated services, rejected records, known gaps in the requested area or a measured plate conflict returns 3. Read the report in that case. An input or processing failure returns 1 and command-line syntax errors return 2. A successful exit carries no guarantee about survey depth or coverage.

### Search additional tables

```sh
astrocrab field image.fits --online --all --report extended.json
astrocrab view image.fits --online --all
```

Use this option after inspecting the ordinary results. It can contact many servers and take substantially longer. The additional search uses VizieR tables selected by coverage at the **field centre** and positional services discovered through the Virtual Observatory registry. It can miss tables that cover only the edge, private holdings, services missing from the registry or catalogues that require a different protocol. A request to an additional table asks for a cone over the field. For VizieR the [query parameters](https://vizier.astro.unistra.fr/vizier/vizHelp/args.htx) request columns and computed J2000 coordinates. Position, radius and query parameters can be visible to these services.

For each additional table the report retains usable positional candidates, the original returned fields and the service outcome. Coordinates must pass the supported unit and cone checks. These positions have no epoch correction and an assumed error floor of 1 arcsecond. They cannot supply calibration stars. Treat the extra entries as leads and verify the original publication before using its classifications or photometry.

Up to six additional requests can run at once. The limit is 5,000 rows per table and 65,536 extra rows in total, with an additional 48 MiB estimated table data budget. Check for skipped or truncated data, failed discovery and partial responses even when some tables return objects. A service can also impose a lower limit. The [extended point query](identify.md) keeps at most the nearest candidate from each additional table.

### What the services returned

- The field request uses the configured catalogue definitions and normal HTTP safeguards. It uses a single route per remote source. Local TNS and exoplanet indexes follow their usual refresh policies. The command does not query mirrors or point services for each object.
- Each service retains at most 5,000 rows. Requests for an extra row reveal silent limits where supported. When a VOTable reports overflow, the command retains validated rows and records the truncation. An unreadable, malformed or oversized response can yield no usable rows. The transport limit for remote cone responses is 8,000,000 bytes.
- `catalogue.services[]` identifies each stream by a one-based `id`, a source code and a display title. It gives the query, input files, timestamps where known, record counts, limitations and a status of `ok`, `empty`, `partial`, `truncated`, `failed` or `not_asked`. A successful empty answer differs from a failure. `counts.requests` counts newly scheduled service searches and `counts.responses` counts usable streams, including loaded files and valid empty answers.
- `coverage` compares the original query cone to the cone needed now. It can be `full`, `partial`, `outside` or `unknown`. Reusing a search after a WCS correction can leave part of the frame uncovered. CSV files without a declared cone have unknown coverage. Saved annotation rows may be clipped to the old image. Their coverage remains unknown even when their selection cone contains the new field. Version 1 of the annotation format rounds query radii to tenths of an arcsecond. A difference within that rounding interval alone cannot prove a coverage gap.
- `catalogue.complete` requires a usable response, full geometric coverage by the available streams, and no known failures, truncation, rejections or rows withheld for missing dates. Even a full cone does not establish survey coverage. Magnitude limits, masks, crowding, classification cuts, proper motion into the field from outside the cone and catalogue selection all affect what can be found.

## Reading an association

The report has schema `astrocrab.field`, version 1. `detections[]` keeps the detector's names (`d1`, `d2`, …), fluxes and uncertainties in image units, S/N, FWHM, flags, full-precision FITS positions and WCS coordinates. The centre of the first FITS pixel is (1, 1). Sky coordinates are in degrees. The projected coordinates of a catalogue record are independent of the measured centroid.

Each entry in `detections[].matches` points to `catalogue.objects[record_id - 1]`. Read its service at `catalogue.services[service_id - 1]`. A record stores its source, name, class, position, photometry, redshift, motion and uncertainties as available. Missing values may be absent or null. For CSV and remote VOTable entries, `data` holds the input cells in the order described by the service's `columns`. The normalized fields follow the source contract. `row` counts input data rows from one. `url_kind=object` identifies a checked object link. `entry_position` opens a sky position. Link templates use the project's fixed patterns.

Matching filters candidates with a spatial index on the unit sphere, then calculates the great-circle offset of each pair. The index handles RA wrap and both poles. `offset_arcsec` determines inclusion. `sigma` divides the offset by the quadratic sum of the centroid error, assumed WCS error and the larger of the published catalogue error and configured floor. Missing catalogue uncertainties may lead to understated errors. This ratio is descriptive. It is not a probability.

| Indicator | Interpretation |
| --- | --- |
| `nearest` | Unique closest row from this source to the detection. Ties within a billionth of an arcsecond do not select a winner. |
| `mutual` | The detection is also the unique closest detection to this row. |
| `shared` | More than one detection lies within the search radius of this record. All remain in `detection_ids`. |
| `group` | A local set of positionally compatible rows from distinct sources. No row is merged or deleted. |
| `matched` | A single compatible group with no shared record. This may involve several catalogues. |
| `ambiguous` | Competing groups, shared records or a crowded search. |
| `unmatched` | A search was possible but no supplied row met the radius. |
| `unobserved` | No usable supplied stream covered the search disk for this detection. |

Groups are built in increasing offset order. A candidate must agree with every member of its group, with no repeated source code or incompatible known kind. The grouping tolerance is one third of the match radius, bounded between 0.1 and 1 arcsecond and capped at the match radius. This is a review aid. Distinct objects may still coincide. With more than 256 candidates at one detection the command retains the pairs, sets group zero and flags ambiguity. Above two million total pairs the command stops and asks for a smaller radius or catalogue.

For a dated image, proper motions use a linear tangent-plane correction in mas per year, with the east component already multiplied by cos(dec). The catalogue position and reference epoch remain intact. `match_ra` and `match_dec` hold the coordinates used to associate the row. When the epoch cannot be established, moving rows remain in the report with `missing_image_epoch`. Their coordinates are withheld from matching. Replaying a report starts from the original position.

## Check the plate against catalogues

For a raw image, `field` checks the header WCS against available reference stars. For a solved image pass `--solution solution.json` with the new FITS. Astrocrab binds the reference information to the solution and the FITS. A missing solution on a calibrated image, or a catalogue fit without named sources, leaves the plate unverified. Older reports still open.

For catalogue fits the check excludes the fitting sources, known mirrors, the same input digest and lists with positions repeating the solution within one milliarcsecond. The report lists excluded service IDs. Use meaningful source names. These checks cannot identify all derived catalogues or shared calibration errors. The scatter on withheld stars measures the fit within its own reference system.

With `--save-stars`, add `--reserve-check` to prefer one named source with at least 24 eligible stars, favouring Gaia. If none qualifies, the usual combined selection applies. Keep the full catalogue for the subsequent comparison. The desktop field query uses this option and, when querying from an image, allows an extra pointing margin of a quarter of the shorter dimension, clamped to 10–100 pixels and subject to the 7200 arcsecond query limit. Review coverage again after solving.

The check uses clean detections with S/N at least 6, ellipticity at most 0.4 and FWHM of at least one pixel. Each stream needs six eligible [reference positions](#astrometric-reference-candidates). Up to eight streams are checked separately, preferring Gaia and then larger reference samples. The [doctor](doctor.md) comparison searches a quarter of the shorter image dimension, limited to 10–100 pixels, and evaluates the correction with a tolerance of one pixel. The test uses the rectangular image extent. Masks, incomplete footprints, large shifts and missing epochs can limit the result.

* **consistent** means at least one clean response supports an affine check with 12 or more associations spanning at least 18% of the image, RMS at most 0.65 pixel and maximum displacement plus three estimated errors within one pixel. Any measured conflict overrides this result. An image and catalogue can still share a bias.
* **conflict** flags a measured offset or excessive scatter. Check plate coordinates, centroid quality, star selection and epoch. The WCS is left unchanged. Retain the angular offsets and review each possible association. All pairs have `sigma: null`.
* **unverified** means the available positions could not establish a comparison. The field may be far from the expected sky region.

The report records `plate_check.status`, `checks` by service and the number of eligible streams. The CSV column `plate_check` carries the overall result or stays empty when there was no check. The viewer recomputes the check when opening saved data.

## Discover

The [comparison viewer](view.md#local-depth-and-evidence) adds an evidence grade beside a candidate when references are loaded. The field report still records catalogue coverage, astrometry and eligibility. Review the layer measurements separately. A measured peak can repeat across epochs even when it has no catalogue match.

Open **Discover** in the [desktop viewer](view-native.md) or review a saved field in HTML. For the [practice field](../site/examples/field.zip), unzip the archive and run these commands inside its field directory.

```sh
astrocrab solve target.fits --catalogue atlas.csv --offline \
  --output solved.fits --report solution.json
astrocrab field solved.fits --solution solution.json --offline \
  --catalogue atlas.csv --catalogue infrared.csv --catalogue blue.csv \
  --discover --report field.json --csv pairs.csv
astrocrab view solved.fits --field-report field.json --offline --no-open -o review.html
```

The synthetic field has 169 detections. Five of six unmatched sources pass the review cuts. The sixth, d163, lies outside the area checked against catalogue stars. Inspect each candidate in another exposure, check detector artefacts, catalogue depth, epoch and possible motion. A missing counterpart cannot prove novelty. These cuts target compact objects and can miss diffuse emission or extended galaxies.

* The plate must be consistent. A usable search requires full geometric coverage, no known gaps or withheld records and at least two named catalogue families, each contributing a distinct matched position on this frame. Duplicate coordinates and known mirrors do not establish independent coverage.
* Review requires an unmatched detection within the checked star footprint and within the fitted area when applicable. It must have no flags, S/N at least 8, ellipticity at most 0.4 and FWHM of at least one pixel and within a factor of two of the field estimate when available.
* The edge margin is at least three pixels or twice the FWHM, whichever is larger. The match radius must cover twice the pixel pitch and twice the larger of the centroid and assumed WCS errors. A catalogue neighbour within twice the match radius holds the detection for inspection.

`--discover` shortens the terminal table. JSON and CSV keep all detections. Read `discover.blocked_by` before interpreting an empty list, even after exit 0. `discover.review_ids` orders detections by decreasing S/N. Each detection has a `discovery` state, reasons and optional rank. Opening a field report against a FITS recomputes these decisions. An exported HTML page is a snapshot.

## Local catalogues and exports

Repeat `--catalogue FILE` for several CSV or JSON files. Adding `--online` includes the service batch as well. Files may contain up to 400 MiB of UTF-8 data each.

- An optional first line such as `# astrocrab-cone 359.979 36.85 2000` records the original query centre in degrees and radius in arcseconds. Use it only for a complete export of that cone. Positions must fall inside the declared cone. The file alone cannot prove completeness. Ordinary CSV files can still contribute matches and reference stars.
- CSV requires `ra,dec` in degrees. Optional columns include `name,source,title,kind,class,mag,band,z,error_arcsec,diameter_arcmin,axis_ratio,angle_deg,ref_epoch,pmra,pmdec`. Supply epoch and both motion components together. CSV rows outside the selected cone are counted separately. Unusable rows are counted with up to 100 example reasons.
- `--save-catalogue` writes `astrocrab.field.catalogue` version 1. The separate records preserve original coordinates and service status. Both this JSON and a complete field report work with `--catalogue`. Previously measured detections and pairings are discarded on replay.
- JSON from `annotate --report` or `region --json` may already have combined entries. An imported combined row retains its cited sources and is flagged `combined_input`. The original individual positions cannot be reconstructed. A service marked `summary_only` has no independent raw table in that report.
- `--save-stars` writes a separate reference sample for `doctor` and `solve`. Within 1 arcsecond the selection prefers Gaia, then smaller published error and brighter magnitude. The complete catalogue still contains every supplied candidate.
- `--csv` is a long association table with one row per pair, unmatched detections and unused records. It includes a status row for each service with no records. Use the catalogue JSON for reuse. `--format table|csv|json` controls standard output and `--limit` limits the terminal table.

### Astrometric reference candidates

`field --save-stars`, `doctor --catalogue` and `solve --catalogue` apply the same row eligibility checks. A stellar classification is distinct from a position used for a fit.

- Classified or locally declared stars and variables qualify unless their classification is flagged as unreliable.
- Unclassified `gaia` and `gaia_vizier` positions need a magnitude from the same source and a published positional error of at most 0.2 arcsec. A different class label, such as `G` or `QSO`, rules out this exception. The sample flags them as `gaia_position_only`.
- A CSV with missing or empty type and no class can provide positions for a fit. The same applies to untyped local annotation lists. These candidates retain their missing type and receive the `local_position_only` flag. Supply a curated list or set `kind` explicitly in a mixed file. A blank entry alone cannot establish that an object is stellar. Use `unknown` to withhold an unclassified non-Gaia row.
- The checks exclude known galaxies, extended diameters, reported errors above 1 arcsecond and merged multi-service rows whose position cannot be attributed independently. The matching catalogue still keeps those rows.

Check `catalogue.selection` for counts and limitations. `reference.position_only` in the local doctor and solve reports counts candidates without a stellar classification after epoch filtering. The doctor astrometry measurements count actual associations of this kind in `position_only_associations` and mark each listed pair with `position_only`. Counts can differ because the exported sample also cuts to the cone and removes nearby duplicates. Moving positions require a reliable image date for a fit. Prefer at least 25 candidates spread across the image. The local solver requires at least 12. Validate the residuals independently.

### Checking provenance

Compare `image.sha256` to `sha256sum image.fits` before using a report on a frame. The hash is over the original file bytes, including any external gzip wrapper. Also verify the selected HDU and plane. A solved copy with a changed header has a different hash. Recompute the associations on that copy using the saved catalogue. Each service retains the sequence of input file names and SHA-256 digests in `inputs`. When available, `response_sha256` covers the decoded HTTP response body used by the VOTable reader. Digests permit comparison with retained originals. They do not authenticate an edited report.

## Return to a result

```sh
astrocrab view solved.fits --field-report field.json --offline
astrocrab view solved.fits --field-report field.json --no-open -o review.html
```

Use the exact measured file. A new measurement on an edited header or another plane needs a fresh report. The viewer rechecks the digest and frame, repeats the measurement with the saved settings and rebuilds the associations from the saved rows. It refuses incompatible reports. The tests validate internal consistency. Keep the original catalogue files and service metadata to audit the provenance.

## Repeat the offline checks

```sh
cargo test --locked --lib field::
cargo test --locked --test field --test annotate
cargo build --locked
python3 scripts/check-field.py target/debug/astrocrab --records 10000
```

The Python check uses NumPy and Astropy. It compares all associations against a brute-force sky search and checks the WCS, image digest, reverse record references and replay. The Rust tests include mock service overflow, missing answers, cached data, proper motion, ties, shared neighbours, RA wrap and the poles. No remote service is required.
