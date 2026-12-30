# Identify

Say what is at one pixel of a FITS image: measure the source there, ask the services about its position, and write a
report. `look --report` writes the same report from a position.

```sh
astrocrab identify sky.fits --pixel 50 35 --report sky.html --report sky.md --report sky.json
astrocrab identify sky.fits --pixel 50 35 --offline          # measure only: no service is asked
astrocrab identify sky.fits --pixel 50 35 --replay answer.json   # use a saved `look --json` answer, no network
astrocrab identify sky.fits --pixel 50 35 --cutout check.png     # also the comparison of `cutout`
astrocrab look 150.1056981 2.1931705 --report look.html
```

For a reproducible single-thread measurement in Astrocrab
0.7.0, use `astrocrab identify sky.fits --pixel 50 35 --threads 1 --offline`.
The thread budget applies to FITS reading and source measurement. The native
viewer passes its budget to the local `identify` command when you press Query.

## Look beyond the primary catalogues

Use `astrocrab identify sky.fits --pixel 50 35 --all --report point.json` for a wider search, or choose **More catalogues** → **Search VizieR and VO** in the [native viewer](view-native.md). This explicitly asks many additional servers about the selected position. It can be slow. The normal identification and its evidence remain separate. The extended results give at most the closest candidate from each additional table and report missing replies. An additional neighbour by itself cannot establish identity.

`--all` conflicts with `--offline` and `--replay`. Open a saved identification with `astrocrab view sky.fits --identify point.json --offline`. For measurements of every detection and all retained nearby rows, use [field](field.md).

### Catalogue values

In the native window, expand **Details** for a record. If the service supplied these values, its JSON match has an optional `published` object. It keeps the original position, position error in arcseconds, proper motion in mas/yr (RA includes cos Dec), the year used for propagation, the magnitude with its band, the redshift and the reported outline. The outer `position` is the one used for matching. The outer `error_arcsec` combines uncertainty terms. Missing quantities remain unknown. Records from different services can describe different objects even at very small offsets.

**Save answer** writes the full JSON for [later use in the viewer](view-native.md#reopen-results). **HTML** and **Markdown** export readable reports from the same answer without another query.

## The pixel

`--pixel X Y` takes the centre of the first pixel as 1,1, as the FITS standard does, with decimals allowed. `--origin 0`
reads zero-based array indices instead (NumPy). Other programs differ in their convention: check the one that gave you
the pixel. The report writes the pixel as given, as a FITS pixel, and in the sky, so the three can be compared.

A pixel outside the image, or not a number, is an error before any service is asked. A pixel within 5 pixels of the
edge is a warning. The conversion to the sky uses the WCS of the image (TAN, TAN-SIP, TPV, SIN or SIN-SIP, as the rest of Astrocrab).
Before anything else the position is converted back to a pixel, and if it does not come back to the same place within
0.001 pixel the WCS is refused. The difference is in the report (`image.wcs.roundtrip_pixels`); on the test images it
is below 1e-6 pixel.

## What is measured

The detection is that of [detect](detect.md), at 5 sigma, on a window of up to 513 x 513 pixels around the pixel
(smaller images are measured whole, and then names and numbers are exactly those of `detect`). Sources within
`--search` pixels (3 by default) of the pixel are candidates:

| Result | Meaning | The services are asked at |
|---|---|---|
| `single` | One source. Centre, error (1 sigma, pixels and arcseconds), flux, S/N, width and flags are given. | The measured centre |
| `multiple` | Several. All are listed with their distance. None is chosen. | The pixel itself |
| `none` | No source of 5 sigma or more. This image shows nothing there at this depth; it does not say that nothing exists. | The pixel itself |
| `unavailable` | The pixels could not be measured (a constant image, a truncated file). The reason is given. | The pixel itself |

Other detections within 30 pixels are listed as neighbours. The error of the query is the measured error and
`--wcs-error` (0.5 arcseconds by default) added in quadrature. That value is an assumption: nothing in the file
measures it. For a source that is flagged (edge, saturated, blended, extended...) half its width is added, because its
centre depends on the method. For a pixel without a measured source the error is half a pixel and `--wcs-error`.

## Header, date and observatory

The report gives the date the header says, and which keyword gave it (the middle of the exposure). A date given with
`--date` is shown apart, as supplied by you; it replaces the header date in the query, and the report says so. Without
either, the Solar System services (SkyBoT, JPL) are not asked, because their answer is about one night, and the verdict
cannot be `not_found`: it is lowered to `inconclusive`. The observatory comes from `--observatory`, or the keywords
`OBSCODE` or `MPCCODE`, or is the centre of the Earth, which can put near asteroids arcseconds away. Telescope,
instrument and filter are copied as the header gives them, without control characters.

## The sky

The services are asked with the same code as `look`, so the verdicts are the same: `identified`, `listed`, `uncertain`,
`not_found` and `inconclusive`. None of them says that something is new. Catalogues are incomplete and have depth
limits and footprints. The report keeps apart:

- **no match**: the service covers the place and lists nothing;
- **no match, coverage unknown**: it lists nothing but does not say what it covers;
- **not covered**: it does not cover the place;
- **no answer**: it failed, or was set aside after repeated failures. Nothing can be said from it;
- **not asked**: `--offline`, or the Solar System without a date.

`identify` exits with 3 if some service did not answer or the verdict is `inconclusive`, as `cutout` does when a survey
fails. With `--offline` and `--replay` no network is used at all.

## The report

`--report PATH` (repeatable) writes HTML, Markdown or JSON, by the extension. All three come from one document, the
JSON, which keeps the answer of the services unchanged under `sky.outcome` (the JSON of `look --json`) and adds
`analysis`. Its schema is `astrocrab.report`, version 1. Measurements, position coincidences and published
classifications are separate sections: Astrocrab does not classify, and the class of each object is the word of the
service that gave it.

- **Coincidence groups.** Matches whose positions lie within 1.5 arcseconds of the first of the group are listed
  together, with every name as an alias, the largest separation among them, and the separation of each to the position
  asked, to the pixel and to the measured centre. Positions agreeing is a hint, not an identification.
- **Disagreements.** Reliable classes of different families (star, galaxy, transient, Solar System) in one group.
- **Host galaxy.** The same ranking as `look`, with its doubt, if any.
- **Links.** Built from fixed patterns and numbers. Object links exist only for names that pass a strict pattern and
  only to the service that gave the name (SIMBAD, NED, TNS). Anything else gets no link.
- **Safety.** HTML has no script, no external resource and a content security policy; every text of a header or a
  service is escaped, and control and direction characters are removed. Markdown escapes the characters that mean
  something. The tests inject tags, scripts, links, quotes and a right-to-left mark.

Before you share a report: HTML, Markdown and JSON reports show the paths that the command was given. An absolute path can contain your user
name or computer name. Run the command from the folder of the image with relative paths, and read the report before sending it.

## Limits

- Detection is for stars and small galaxies. It does not deblend sources closer than the search radius: they are
  listed as `multiple`.
- The measured error is statistical. The position of a catalogue has its own epoch and error; proper motion is
  applied only where the catalogue gives it.
- `--wcs-error` is not measured. [doctor](doctor.md) measures it against a reference.
- A service that does not publish its footprint cannot prove that it covers a place.
- The Solar System is asked once, at the date given. A moving object is placed correctly only if the date and the
  observatory are right.
- The windowed measurement can differ a little from `detect` on the whole image for large images, because the
  background is estimated on the window.

## Measures

Offline, on this machine (16 threads): 0.014 s for 256 x 256, 0.014 s for 1024 x 1024 and 0.048 s for 3072 x 3080
pixels (median of 9), peak memory 11 MB. `scripts/identify_benchmark.py BINARY` repeats it. Nothing here replicates a
Gnuastro program, so there is no comparison with Gnuastro: the detection is `detect`, compared in [detect](detect.md).
The time with services is theirs: a full lookup took 36 seconds on 2026-12-26 because one server took too long.
