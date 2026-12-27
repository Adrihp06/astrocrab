# `doctor`: is this image fit to be used?

```sh
astrocrab doctor m101.fits                           # the checks that need no reference; nothing is asked
astrocrab doctor m101.fits --catalogue stars.csv     # also compare the WCS with these catalogued stars
astrocrab doctor m101.fits --online                  # also ask the public services for the stars of the field
astrocrab doctor m101.fits --catalogue stars.csv --json --report doctor.json
astrocrab doctor cube.fits --part 1 --plane 2
```

HDUs start at 0. Planes start at 1, with the third FITS axis varying first. The pixel checks inspect
only that plane. Checksums cover the whole HDU. A sky coordinate coupled to a higher axis needs a
multidimensional transform and cannot be verified with a two-dimensional WCS.

`doctor` reads the image and never writes it. It is local by default: without `--catalogue` or `--online` no file but
the image is read and the network is not touched. It runs eight checks and gives each one a status, the numbers behind it,
what to do about it and what the check cannot tell.

## Statuses and exit codes

| Status | Meaning |
|---|---|
| `ok` | Measured, and nothing wrong was found |
| `warning` | Measured, and something is degraded or could not be confirmed |
| `fail` | Measured, and something is wrong |
| `not_evaluable` | The data needed to decide are not there. Nothing is said in either direction, and it is never counted as `ok` |

Exit code: `0` every check ok, `2` a warning and no failure, `3` nothing wrong was found but some check was not
evaluable, `4` a failure (a warning or failure wins over a check that was not evaluable). `1` is for a command that cannot
run: a file that does not exist, a bad option, a catalogue that cannot be read, a `--report` that is refused. A damaged or
truncated image is a finding (`4`), not an error of the command.

## The checks

| Check | What is checked | Fails when | Warns when | Not evaluable when |
|---|---|---|---|---|
| `fits` | The file opens, has an image, the pixels can be read, `DATASUM` and `CHECKSUM` if the file has them | Not FITS, header or data truncated, no image, `DATASUM` disagrees with the data | `CHECKSUM` disagrees but the data are right (the header was edited) | |
| `date` | The observation time, its source and whether position lookups can use it | Absent or invalid time, an implausible date, conflicting archive times | Day without a time, disagreement between standard fields, a usable archive time only | |
| `wcs` | The WCS is there, complete, inverts at the centre and the corners; pixel shape; keywords that contradict each other; the pointing keywords of the header against the WCS | No WCS, an incomplete one, one that does not invert | A pixel 1% longer on one axis, axes 0.5 degrees from square, a scale outside 0.01 to 100 arcseconds per pixel, CD and CDELT that disagree, SIP terms without `-SIP`, a pointing farther than the field is wide | A projection or frame this program does not read (only TAN, TAN-SIP, TPV, SIN and SIN-SIP in ICRS or J2000) |
| `scale` | The scale of the WCS, the one the optics in the header give (`XPIXSZ`, `FOCALLEN`, `XBINNING`), and the one the catalogued stars give | No scale at all, the optics disagree by more than 10%, the catalogued stars give another scale | The WCS is 2, 3 or 4 times the optical scale and the header does not state that binning; only the optics give a scale | |
| `stars` | Compact sources found by the same code as `detect`, and how many are usable | None usable, or the image cannot be measured (blank) | Fewer than 10 usable | |
| `saturation` | Where saturation begins and how many pixels are at or above it | At least 1% of the pixels | Any pixel | No level in the header, no flat top, and no integer full scale |
| `nodata` | NaN or infinite pixels, and zones filled with one value | At least 50% empty | At least 1% empty | |
| `astrometry` | Where the WCS puts the compact sources against where catalogued stars are | The WCS is displaced (anywhere in the image) by more than the tolerance | More than half the tolerance, or the sources scatter more than the tolerance about the fit, or a consistent shift was not found | No reference given, no service answered, too few sources, or too few catalogued stars in the frame |

Every remedy is tied to a finding of its own check and is written as a condition ("if the acquisition log has it, add ..."):
none is general advice, and none invents a value. The one that comes with numbers (a `CRPIX` that would remove a pure shift)
is computed from the data, comes with its uncertainty, and is only offered when the correction found is a shift and not a
change of scale or turn. `doctor` never applies it: apply it to a copy and run `doctor` on the copy.

### Date

`date` reads the date the way `identify` and `annotate` do (so a date `doctor` accepts is a date they use). Both keywords are
shown. If they disagree by more than the exposure time, that is a warning. A date in the header is the file's own claim: it
cannot be checked against the sky here.

In 0.7.0, a WISE exposure with `MJD_OBS` or `DATE_OBS` alone
gets a warning when its time can be read. In the JSON, `sequence_utc` and
`sequence_keyword` show the time and keyword used by `moving` and `compare`.
An explicit midpoint already includes the exposure correction. A pair of
archive times must agree to within one second after the correction. A broken
clock value, a conflict or an unsupported `TIMESYS` leaves the sequence time
empty and fails the check. Standard observation keywords take precedence.

`used_utc` and `used_keyword` stay empty for an archive-only time. Check the
observing position before supplying a time to `identify` or `annotate`. For
example, a geocentric prediction can miss a nearby asteroid observed from a
spacecraft.

The old form `dd/mm/yy` of old archives (HST FOS, FOC, HRS, UIT...) is read only as FITS 4.0 (4.4.2.2) defines it: day, month and a
year of 1900 to 1999, with the hour of `TIME-OBS`, `UT` or `UTC-OBS`. Nothing else is guessed: not `mm/dd/yy`, not a 4-digit year, not
`22/04/93 GMT`. It is shown as written (`utc` of the keyword, `form` says it is the old one) and it is a **warning**: the standard
does not say whether it is the start, the middle or the end of the exposure, and without `TIMESYS` the time scale is not declared. So no
half exposure is added, `used_utc` stays empty, and `identify` and the other commands do not use it (give `--date` if the archive
documents the instant). Without an hour, only the day is shown.

### Scale

The scale is the square root of the area of a pixel at the centre, from the WCS. The optics give `206.265 * pixel size (um) /
focal length (mm)` arcseconds per pixel. Only reliable optics are used: a pixel of 0.5 to 50 micrometres, square, a focal length
of 10 to 30000 mm and a binning of 1 to 16, equal on both axes. Programs differ in whether `XPIXSZ` is the pixel of the sensor
or the binned one, so the WCS is compared with both readings (with and without the binning) and agrees if it matches either to
10% (a nominal focal length is not better than that). A scale that is a whole 2, 3 or 4 times the optical one, with no binning in
the header, is reported as consistent with that binning and not as an error. Nothing is guessed when `XPIXSZ` or `FOCALLEN`
are missing: the check says that compatibility with the optics is not evaluable and gives what is missing.

If the catalogued stars were compared, their scale is also reported (true pixel over WCS pixel, with its uncertainty), and
when the stars agree with the WCS and the optics do not, the check says that the suspect is the optics in the header.

### Saturation

The level comes from the first of these that exist, and the lowest is used when more than one does:

1. `SATURATE` in the header (given by the file, with no uncertainty; it is ignored for Pan-STARRS stacks stored as arcsines);
2. a flat top: the highest value is shared by at least 3 pixels, 2 of which touch another, and is more than 8 sigma above the
   typical level (an exact value);
3. the full scale of an integer pixel type (255 for 8 bits; 65535 for unsigned 16 bits; 32767 for signed 16 bits) if any pixel
   reaches it.

The report gives the level and which of these it is, the pixels at or above it, the number of groups (stars) they form, and
the pixels at 95% of the level. Stars flatten a little below the nominal level, so the second number is the sensitivity of
the first to where the level really is. If the header level and the flat top differ by more than 2%, that is said. For float or
calibrated images without `SATURATE` and without a flat top the check is not evaluable: it is not "no saturation". Saturated
sources are flagged by the detection and left out of the astrometry check.

### Compact sources and catalogued stars

What `detect` measures are **compact sources**: a source is not shown to be a star, only to be compact and unflagged. A
**catalogued star** is an entry of a reference catalogue of a star kind. The messages keep the two names apart, and the
astrometry check is the only place where the two meet. When the image has too few bright sources to measure their width,
`detect` has to guess it and flags real stars as extended; `doctor` then uses the median width of the sources it found and says so.

## Astrometry against catalogued stars

The reference is `--catalogue FILE` (a CSV with `ra` and `dec` in degrees and, if there are, `name`, `kind`, `mag`,
`error_arcsec`; or the JSON of `region --json` or `annotate --report`), and/or `--online` (the same services as `annotate`, asked
once for the field, stars only). Only objects of a star kind, or with no kind, are used. A catalogue that is a list of galaxies
is not a reference for the stars: galaxies and other kinds are left out and counted. Without either option the check says it is not
evaluable.

The WCS in the header is not trusted and is not the thing measured: the reference is projected into pixels *with* it, and
the compact sources are compared with it.

1. The offsets from every compact source to every catalogued star within `--search` (default 100 pixels, or a quarter of the
   image) are counted in 2 pixel bins. A real shift makes many pairs agree on one offset; chance pairs spread out. The peak is
   accepted only if the Poisson probability of that many pairs in a window of 6 x 6 pixels, given how many pairs there are in all,
   times the number of places looked at, is below 1e-4, and it has at least 6 pairs.
2. If there is no such peak, the compact sources are scaled about the centre by 0.75 to 1.33 in steps of 2 pixels at the edge, and the
   best peak of all those tries is judged with the probability multiplied by the number of tries. This finds a wrong scale. A
   turn is not searched: a turn of the WCS is found if the shift peak is found at all, which in the controls was up to 2 degrees
   in a 512 pixel image, and not at 5 degrees.
3. From the peak, compact sources and catalogued stars are associated one to one (the nearest first, within 3 pixels at first and
   then within 4 sigma of the fit, between 1 and 4 pixels), an affine correction is fitted (a shift only, if there are fewer than 12
   associations) with the pairs 3.5 sigma from the fit left out, and the association is made again with the fitted correction until
   it does not change.
4. Offsets are measured on the sky, in the tangent plane of each star, so that nothing depends on where right ascension wraps
   (checked across RA = 0).

What is reported: the number of associations out of how many compact sources and catalogued stars, and how many would be chance
(density times area); the peak, with its chance probability; the **offsets WCS minus reference** east and north, in arcseconds,
their median, the uncertainty of the median (1.2533 sigma / sqrt(N)) and their scatter (1.4826 MAD); the median and largest
separation; the correction that fits, as a shift of the centre with its uncertainty, the scale (true pixel over WCS pixel) and the
turn with theirs, and the largest displacement over the centre and the four corners with its uncertainty; the rms residual after
the fit in pixels and arcseconds; and every association in `pairs` (up to 1000: pixel, WCS position, reference position, offsets and
residual), so that anyone can recompute the medians. A positive east offset means that the WCS puts the star east of the
reference. A shift of the header by `CRPIX + d` gives a recovered shift `+d`.

The verdict uses the lower bound of the largest displacement (the estimate minus 3 sigma): it is `fail` above the tolerance
(`--tolerance`, default 1 pixel) and `warning` above half of it. The scatter about the fit is also compared with the tolerance.

### What the distinct "no" answers mean

| Result | Meaning | Status |
|---|---|---|
| Enough on both sides, a consistent shift, within tolerance | The WCS agrees with the catalogued stars | `ok` |
| Enough on both sides, a consistent shift, beyond tolerance | The WCS is displaced, or has another scale or turn | `warning` / `fail` |
| Enough on both sides, no significant peak | **Not confirmed.** The WCS may be off by more than `--search`, be turned, or the catalogue may not belong to this field or epoch. It does not say which | `warning` |
| Too few compact sources (fewer than 6) | The image does not give enough to compare | `not_evaluable` |
| Too few catalogued stars in the frame (fewer than 6) | **The reference is too sparse here, or does not cover the field.** This says nothing about the WCS and nothing about the sky | `not_evaluable` |
| No reference given, or no service answered | No reference. A service that does not answer is never taken for an empty sky | `not_evaluable` |

## Limits, stated

* **The reference is not the truth.** Where the WCS and a catalogue disagree this check cannot say which one is wrong. It measures
  agreement between two independent lists of positions, one from the image and one from a catalogue.
* **Epoch differences.** Stars with a full motion solution can be advanced to the image epoch.
  Stars without one keep their supplied coordinates. See [position propagation and cross-validation](epochs.md)
  for units and the date requirement.
* **Detection centroids** are those of `detect`. A bias of its centroid (blends, bright neighbours) is not separated from an offset
  of the WCS. The positional error of the catalogue is read only if the file gives `error_arcsec`, and it is not added to the
  uncertainty: the scatter of the associations already contains it.
* **Distortion.** Only a shift, scale and turn are fitted. A WCS with distortion that the header does not describe leaves a
  scatter, which is reported and can raise a warning; it is not fitted away.
* **A turn beyond a few degrees, a flipped image and a WCS off by more than `--search`** are not found by the method; the answer is
  "not confirmed", never an invented correction.
* **No residual or absence is a discovery.** A compact source with no catalogued star, or a catalogued star with no source, says
  nothing here: doctor does not look for new objects, and the incompleteness of a catalogue or of an image never means that something
  is new.
* **The pointing keywords** (`RA`, `DEC`, `OBJCTRA`) are compared with the WCS only as a header against header consistency check
  that can flag a contradiction; they never confirm a WCS.
* **No machine learning** and no classifier of the nature of an object is used anywhere.

## JSON

`--json` writes schema `astrocrab.doctor` version 1:

```text
schema, version, file, part
overall:  verdict (healthy | warnings | incomplete | failures), exit_code, counts
reference: mode (none | file | services | file and services), what was read, used and left out; services asked and failed
checks:   [ {id, title, status, summary, measurements, evidence, remedies, limits} x 8 ]
notes, exit_codes
```

New fields may be added to `measurements`; the existing ones keep their names and meaning. Numbers carry their units in the key
(`_arcsec`, `_pixels`, `_degrees`).

## How it was checked

`tests/doctor.rs` (21 tests) builds fields with a WCS of its own and a catalogue made from the true positions, so the reference is
independent of the header under test. A healthy frame (all ok, 120 of 120 stars associated, displacement < 0.2 pixels) and damaged
copies: a header shifted by 1 to 52 pixels (recovered within 0.25 pixels in the tests, and within 0.0006 pixels in the script for 0.2 to 60), by CRVAL in arcseconds
east and north, a wrong scale (0.88 and 1.15 times: found by the optics and by the stars), a turned WCS, no date, a date that is not
one, a day without a time, a future date, no WCS, an incomplete WCS, a projection that is not read, saturated frames with and without
`SATURATE`, saturated stars left out of the comparison, NaN zones, a truncated file in four places, a text file, a bad `DATASUM`, a
field with too few stars and a reference with too few, a rough reference (0.3 pixel jitter and 12% displaced stars), a catalogue
with galaxies and duplicates, a field across RA = 0, a WCS further off than the search, an unrelated catalogue 12 times, counts in
the singular, and a report that must not write over an image. `scripts/doctor_controls.py` repeats this in numbers (shift, scale, turn,
density, faint stars, rough reference, 60 unrelated catalogues, timing) and compares the integrity verdicts with `astfits --verify`
of Gnuastro 0.23; `scripts/doctor_fuzz.py` damages real files 600 times and checks that nothing panics. The results are in
docs/community-plan.md.

## Gnuastro

There is no equivalent of `doctor` in Gnuastro 0.23. The integrity check (`DATASUM`, `CHECKSUM`) has one: `astfits --verify`, and
the verdicts of both were compared on the same three files (intact, a pixel changed, a header byte changed) and are the same. No
speed is compared: that check is a small part of one `doctor` run and cannot be timed apart, and nothing else in `doctor` has a
Gnuastro counterpart, so no other comparison was made or invented.
