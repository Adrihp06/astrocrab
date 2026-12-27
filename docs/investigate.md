# Follow a faint detection across exposures

A single detection can be a measurement error, a moving object or light already present below a survey's limit. Use individually dated, plate-solved exposures of the same field. Preserve their original detector coordinates. Dithers let you check fixed sensor structure.

```sh
astrocrab investigate night/ --sky 150.1056981 +2.1931705
astrocrab investigate night/ --selection field.selection.json --report evidence.json
astrocrab investigate night/ --catalogue field.csv --review --csv shortlist.csv
astrocrab investigate night/ --unknown unknown.jsonl --json
```

Everything here runs locally. The command accepts files or folders and uses the same HDU and plane numbering as [view](series.md). Give one option to select the positions or omit all three to scan the union of detections. With `--selection`, one file must match the saved viewer checksum, HDU, plane, pixel and sky position. Keep the same detection threshold and supply an appropriate radius in arcseconds when image scales differ.

## What counts

* The detector measures each exposure separately. The audit keeps the original flux, centroid, formal error, width, S/N and flags. The default matching radius is 1.5 times the median pixel scale. A close neighbour in either direction can make the assignment ambiguous.
* The default repeat criterion is two clean measurements in eligible exposures. Detector coordinates must change by more than three pixels. A repeat with identical pointings stays under `sensor_not_tested`. The WCS is assumed to be accurate. Check it with `doctor`.
* `masked_repeat` records positions which recur after a dither but lack enough clean measurements. A detection with positive flux, S/N at least 7 and only `bad_pixels` (possibly with `extended`) may contribute a `masked_position`. Inspect the mask. Centroids and flux can both be biased. These measurements add zero clean votes and cannot promote anything to `--review`.
* The input order chooses the first eligible representative of coincident exposure intervals. Unknown dates, unknown or invalid durations, non-UTC time systems, known combined frames, common exposure identifiers, duplicate files and equal decoded pixels cannot confirm another measurement. Frame numbers after a colon in the exclusion reason start at one.
* An additional screen compares signs of second differences at up to 4096 fixed pixel locations. At least 512 common nonzero samples with less than 34% disagreement or agreement trigger a shared-noise warning. Rescaled copies can be recognised this way. Reprojection, stacking and unrecorded shared inputs can evade this check. Structured fields can also cause conservative exclusions. Inspect the provenance before interpreting a repeat.
* The [motion analysis](moving.md) screens for linear tracks up to 1800 arcseconds per hour. It asks for four detections when four dated exposures exist and three otherwise. `--track-frames 3` accepts shorter paths at greater risk of chance alignments. Two frames cannot test for a track. A moving source crossing another detection is ambiguous. Sensor patterns, edge, saturation, blends and cosmic-ray flags remain visible.
* `covered` counts eligible frames containing the position with a two-pixel margin. It measures geometric coverage. A gap, saturation or shallow exposure can hide a source. The program does not infer a limiting magnitude from a missed detection.

## Catalogues and follow-up

Local files use the [annotate](annotate.md) formats. A nearby galaxy is retained as context even if the residual could be a transient. A diameter alone is a circular approximation. Inspect the image or use `compare` with an independent reference. The local-file check covers only the entries present.

`--unknown` reads a complete `unknown --json` stream, including its header and summary. It checks the observation time to one second and checks both the saved pixel and a nearby measured centroid. The old format carries no FITS checksum, so this is a positional cross-check. Service outages, unknown coverage, filters, missing records and stale lookups cannot produce a clean absence. A doubtful lookup stays doubtful.

The text and CSV option `--review` selects clean dithered repeats with a local or saved lookup, no matching entry and no known lookup failure. The detailed JSON retains excluded frames, all positions, nearby objects, the motion and detector checks, and suggested follow-up. A shortlist is a set of places to examine. A catalogue miss alone cannot establish novelty.

Exit 0 means the requested run completed, 1 indicates an input or output error, and 2 marks partial evidence such as an excluded exposure, an incomplete lookup or an exhausted track search. Reports are written only to new files. Inspect `motion_screen` separately, particularly for pairs. A saved report may contain local paths.

## Real control

With the four [WISE W2 observations](moving.md) of 128 Nemesis, the linear screen found one four-frame track at 16.29 arcseconds per hour with an RMS residual of 0.17 arcseconds. The detections have bad-pixel and blend flags. The three-point version also fitted 268 shorter paths. Requiring all four exposures here reduces confusion and can miss a genuine mover that drops out once. This test checks a known object's motion, without asserting an identity from position alone.
