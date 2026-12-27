## Choose a reader

[Download the structural JSON Schema](records.schema.json) (draft 2020-12). Validate one document or one JSONL line at a time. It checks record shape and selected types, permits additional keys and leaves stream order, nested scientific details and units to your reader.

Treat stdout as data and capture stderr separately. JSONL means one JSON object per line. A pretty-printed JSON document can span many lines. Extra keys may appear. Reject unsupported schema versions and retain the original record when parsing fails.

| Command | Output |
|---|---|
| image --json | One object with centre (ra, dec), width_pixels, height_pixels, arcsec_per_pixel, radius_arcsec and nullable UTC date. |
| detect | [16-column CSV](detect.html#what-it-writes) or unversioned JSONL with --json. Same keys, blank values become null and flags become a string array. |
| look, find --json | One outcome. A positive --partial switches to JSONL ending with complete true. |
| batch | JSONL outcomes with name and, for named tables, row. Unusable table entries can instead contain just name, row and error. |
| unknown --json | [astrocrab.unknown v1](unknown.html#json) header, detection records, summary. Missing summary means interrupted. |
| local match | [astrocrab.local-match v1](local-match.html#what-comes-out) header and ordered results, optional [known_at](known-at.html#what-comes-out). |
| local transits | [astrocrab.local-transits v1](local-transits.html) header and ordered results. Check disposition and agreement lists. |
| region, check, log, sources --json | One object per invocation, described below. |
| local update, local load-tns, cutout | Text diagnostics and status. Cutout also writes PNG files. |

## Image and observing records

These are single JSON documents with a string `schema` and integer `version` 1. The schema name in each row follows the `astrocrab.` prefix. For instance, a curve has `"schema": "astrocrab.photometry"`. Use fresh output filenames. In a saved file, a missing quantity can be null even when the command succeeded.

| Command or action | Schema suffix | What to keep |
| --- | --- | --- |
| [identify](identify.html), look or find with `--report file.json` | `report` | `sky.status`, `sky.asked_now`, `sky.outcome` and `analysis`. A saved answer can be stale. |
| [annotate](annotate.html) with `--report` | `annotate` | `objects`, `settings`, image coordinates and the source of each catalogue field. |
| [doctor](doctor.html) | `doctor` | `overall.exit_code`, `checks`, reference details and notes. |
| [moving](moving.html) | `moving` | Exposure times, the `candidates` array, `sensor_defects` and `incomplete` (an array of reasons). |
| [compare](compare.html) | `compare` | `status`, `warnings` and either `rejected` or the two residual lists and sensitivity checks. |
| [investigate](investigate.html) | `investigate` | `frames`, `skipped`, `positions[].records`, `review`, `state` and the coverage evidence. The report retains every position when the CSV uses `--review`. |
| [stack](stack.html) | `stack` | `inputs` retains the reference and each registration result. `full_support` counts pixels with all input samples. `finite_pixels` counts output pixels meeting `min_count`. Inspect `warnings` and `NEXP`. |
| [restore](restore.html) | `restore` | `display_only` is true. `unfiltered_hdu` is 1. Check `method`, `fwhm_px`, `noise`, `damping`, `iterations`, `region` and `warnings`. |
| [photometry](photometry.html) | `photometry` | Match `points[].frame` to `frames[].frame`. Read `relative_flux` within each group. Check warnings and unavailable errors. |
| [deep](deep.html) | `deep` | `image.sha256`, part, plane, coverage, mask, `regions[].sign` and exact one-based inclusive row runs in `regions[].runs`. |
| [Viewer selection](series.html) | `view.selection` | One click, the target pixel, sky position and any saved reports. |
| [Viewer session](series.html) | `view.session` | Image identity, slice, target and display settings for `view --session`. |

For a sequence, `incomplete` is a boolean in `investigate` and `photometry`. Examine frame eligibility and skipped files before counting independent observations. A viewer selection can seed these two commands. A saved session restores the window.

## Lookup schema v4

Field guide for the serialized objects. A question mark below means nullable, brackets denote arrays. A Position has numeric ra and dec in degrees. Times of observation are UTC. Catalogue dates can preserve provider formatting.

```text
Outcome
  schema_version = 4, position: Position, error_arcsec: number, date: string
  verdict: string, reason: string, warning: string?, complete: boolean
  pending: [string], essential_unanswered: [string], counts: status → count
  explanations: [kind], filter: [kind], matches: [Match], sources: [Report]
  host: Best?, possible_hosts: [Host], sweep: Sweep?
Match
  source, name, class?, kind, reliable (boolean), position, epoch?, date?
  separation_arcsec, separation_sigma, compatible (boolean), error_arcsec, chance?
Host
  name, sources: [string], position, shape?, redshift?, separation_arcsec
  separation_kpc?, radii
Best
  all Host keys plus sure (boolean) and optional doubt
Shape
  radius_arcsec, axis_ratio, angle? (degrees)
Report
  source, title, country, essential?, status, detail?, coverage_known (boolean)
  last_good_check?, ms, optional failure and attempts
Sweep
  asked, with_records, empty, failed, seconds, missing_parts: [string]
  records: [Match], failures: [{service, reason, problem?}]
```

Status values are match, empty, not_covered, failed, quarantined and pending. Kinds use the [CLI spellings](cli-look.html) including hyphens. See [decision rules](answers.html) for verdicts. The sweep can be null even when requested in an intermediate record.

## Region schema v4

The root contains schema_version, position, radius_arcsec, filter, asked (source ids), failed (pairs of id and detail), failures (id to Failure), replaced (main id to backup id) and objects. Each object has name, nullable class, kind, position, nullable date, separation_arcsec and sources. The text limit leaves JSON intact.

## Health reports

- Sources returns sources (source, title, country, essential, last_good_check, quarantine) and registry (counts by state).
- Check returns sources (source, result, detail, quarantined, ms, failure, attempts) and nullable registry (checked, ok, outage, unreadable, unproven, newly_broken). Main results are ok, outage or contract.
- Log returns days, sources (source, asked, ok, rescued, failed, median_ms, usual_problem, failing_since, last_answer) and events (utc, command, source, result, ms, problem, explanation, attempts as text).
- Failure includes problem, explanation, advice, temporary, consequence, failing_since and last_answer. Attempts carry server, asked, problem, detail, http_status, bytes, started_ms, queued_ms, ms and shared. A lookup report omits attempts when none failed. A successful retry can still leave attempts.
- Problem codes include name_not_found, unreachable, insecure, timeout, connection_lost, redirected, page_gone, busy, refused, rejected, server_error, reported_failure, unreadable, too_much, left_alone, stale_copy and internal.

## Automate a batch

Use unique names for headerless positions. Named table rows provide a second key. After the initial partial delay, another snapshot can follow every five seconds while work continues. Batch can finish out of order and emit more than once for the same row. This Bash example uses jq and sends positions online.

```sh
printf '%s\n' '210.910675,54.311651,sn,0.5' > targets.csv
astrocrab batch targets.csv --partial 10 > answers.jsonl 2> requests.log &&
  jq -c 'select(.error != null or .complete == true) | {name,row,error,verdict,essential_unanswered}' answers.jsonl
```

Check for one final record or rejection per input. Save stderr and the process [exit code](operations.html#exit-codes). For local streams join results to the header by snapshot and line number within the file. A bad input line can have a null id. Keep partial data separate from final counts.
