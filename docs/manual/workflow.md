## Verify the frame

Start with the [four-step FITS tutorial](../index.html#tutorial) to inspect a real image, read its CSV and look up detection d6. This guide continues with the image metadata and your own exposures.

Download [sky.fits](../sky.fits), a real 256 × 256 r-band [Legacy Surveys DR10 cutout](https://www.legacysurvey.org/viewer/fits-cutout?ra=150.1&dec=2.2&layer=ls-dr10&pixscale=0.262&size=256&bands=r). Credit **Legacy Surveys / D. Lang (Perimeter Institute)**. The viewer supplied the cropped sky image. The FITS download is unchanged. See [terms](https://www.legacysurvey.org/acknowledgment/) and [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

```sh
astrocrab detect sky.fits --json > detections.jsonl
```

The JSONL command writes the same 72 detections with flags as arrays. For d6 the centroid error is 0.0522 arcseconds. The tutorial uses 0.3 arcseconds as an approximate allowance for image placement. When reading this CSV, batch combines the two [in quadrature](tables.html#position-errors). The stack has no usable observation time. Do not assign a single asteroid epoch to it. Try the [three-star exercise](tutorial.html) to check a file conversion.

A World Coordinate System (WCS) maps pixels into sky positions. The supported projections are TAN with optional SIP or TPV distortion and the TPV convention. Check the [reader limits](crabfits.html) before using mosaics. Image inspects the first part with CTYPE1 and CRVAL1. Detect uses the first image or the specified HDU, and the first plane. For mixed HDUs make sure the header, detections and pixels describe the same chip. Pixel centres start at (1,1).

Image tries MJD-OBS then OBSMJD, otherwise DATE-OBS with a time or separate TIME-OBS, UT or UTC-OBS. It adds half of EXPTIME or EXPOSURE in seconds (clamped to 0–86400, missing means zero). A calendar day alone gives no time. A missing WCS requires plate solving for sky work, though detection can still return pixel measurements.

## Investigate a point

Use the position from the [SN 2023ixf lookup](../index.html#example) to compare a point query with a search for galaxies nearby.

Use J2000 coordinates in decimal degrees, RA 0–360 (360 wraps to zero), Dec −90 to +90. For sexagesimal input give RA in hours and Dec in degrees. Quote values containing spaces. Give UTC timestamps with a time zone and use the three-character IAU observatory code. 500 means the centre of Earth. A wrong site or time can displace an asteroid by many match radii.

```sh
astrocrab look 210.910675 +54.311651 --error 0.5 --json > sn.json
astrocrab region 210.910675 +54.311651 --radius 5m --type galaxy
```

These send requests. Compare the [host and matches](answers.html) with the surrounding galaxies. A region can merge compatible classes from different sources within 2 arcseconds. The online answer can change between calls.

## Review a single exposure

If you have another epoch, use `astrocrab view first.fits --overlay second.fits --offline`. Select a detection. Compare its flux in A with the [local limits and evidence](view.html#local-depth-and-evidence) in each reference before deciding whether to subtract the images.

For your own solved ZTF exposure named ztf.fits with valid timing at I41, run the following in a fresh working directory. Substitute your own site. Check coordinate and date diagnostics before the online step. Choose batch for a verdict per detection or unknown for a shorter candidate list. Both send positions online. After detection, run only the query you need.

```sh
astrocrab image ztf.fits
astrocrab detect ztf.fits > detections.csv
```

For individual verdicts, save the JSON lines and join them to your table by row. Check for [row errors and missing coverage](formats.html#automate-a-batch).

```sh
astrocrab batch detections.csv --image ztf.fits --observatory I41 > answers.jsonl
```

For unexplained detections, use the field search instead.

```sh
astrocrab unknown detections.csv --image ztf.fits --observatory I41 --json > unknown.jsonl
```

Inspect the summary and any rejected rows. Create local PNGs first, then compare with a survey only if sharing coordinates is acceptable.

```sh
astrocrab cutout ztf.fits --list unknown.jsonl --no-survey -o local
astrocrab cutout ztf.fits --list unknown.jsonl --limit 5 -o comparisons
```

Check red gaps, flags, other epochs, astrometry and an independent exposure before acting on [unknown groups](unknown.html). Compare the original pixels for measurements.

## Work offline

Once online, run `astrocrab local update` on the computer that will hold the copies. Then disconnect. Bash examples below never send targets.

```sh
echo '{"id":"sn","ra":210.910675,"dec":54.311651}' | astrocrab local match > nearby.jsonl
echo '{"id":"star","tic":307210830,"period_days":3.69,"epoch":1356.2,"epoch_system":"BTJD"}' | astrocrab local transits > signals.jsonl
```

Read each header before the results. Check freshness, snapshot, per-line errors and source problems. [Position matching](local-match.html) cannot exclude a Gaia star. [Transit comparison](local-transits.html) can agree with a false positive. For a retrospective study use [TNS history](known-at.html).

## Review a deep field with care

For compact sources, inspect [repetitions](investigate.html) across dithered frames and use [photometry](photometry.html) at the same sky position. Compare measurements in the same passband. For extended features, map [diffuse light](deep.html) and inspect both signs at several sky scales. Try [the offline lesson](night.html) first.

A missing catalogue entry has many possible causes. Check the following before assigning significance.

1. **Run [doctor](doctor.html).** A wrong date, scale or WCS moves every position. Look at saturation and empty zones.
2. **Check the subtraction.** A residual from [compare](compare.html) is calibrated against its own noise, but the reference has its own
   depth and PSF. A reference shallower than the science image cannot show what it did not record. Read the "reference adequacy" line and
   the flux limit. Look at the negative residuals: if negatives are as common as positives at your threshold, noise is the first suspect.
3. **Read the catalogues as coverage, not as a verdict.** "Not listed" means a service covered the place and listed nothing. If a service
   did not answer, or does not cover the place, nothing can be said. No catalogue is complete at the depth of a deep image.
4. **Ask for a second, independent exposure** of another night, and a reference of another band. One signal in one exposure may be a
   cosmic ray, a satellite, a defect or an artefact of registration. Use [moving](moving.html) when the exposures are dated.
5. **Inspect the pixels** with [view](view.html) or [cutout](cutout.html), against the survey, at the same scale.

Finding nothing in a catalogue, or one signal, is a reason to look again. It is not a discovery, and Astrocrab never labels it as one.
