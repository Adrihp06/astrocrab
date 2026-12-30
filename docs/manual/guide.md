This tutorial follows a real image from download to a reviewed answer. The offline steps were checked with Astrocrab 0.7.0. Online examples use saved responses from 26 December 2026 for
[sky.fits](../sky.fits) (a 256 × 256 pixel r-band cutout from Legacy Surveys DR10; credit below). Steps 1 to 5 work offline. Steps 6 and later send
the **search parameters** (position, radius, date and observatory where used; never pixels) to public services, so their text varies with the day and with which service answers. Exit codes are
listed in [configuration and errors](operations.html#exit-codes).

Image credit: [Legacy Surveys / D. Lang (Perimeter Institute)](https://www.legacysurvey.org/acknowledgment/), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). `sky.fits` is cut to 256 × 256 pixels from Legacy Surveys DR10, band r, and is otherwise unmodified. Any grey-level stretch, circle or label shown in a viewer or picture is added by Astrocrab, not part of the image.

To practice with several exposures without network access, use the [five-frame lesson](night.html). To start with a missing or incorrect WCS, [solve a field](field-guide.html).

## 1. Install and check

Download the archive for your platform from the [home page](../index.html#start), or follow [Install & update](install.html). Then:

```sh
astrocrab --version
```

Save [sky.fits](../sky.fits) in an empty folder and open a terminal there. The commands never write over it.

## 2. Look at the header

```sh
astrocrab image sky.fits
```

```text
Centre  150.100000 +2.200000
Size    256 x 256 pixels of 0.262"
Radius  0.8' to the corners
Date    unknown
```

The image has a sky solution (WCS) but no observation date. It is fine for fixed sources and not for asteroids or other moving
bodies, whose place depends on the date. A date is never guessed: add `DATE-OBS` to a **copy** if your log has it, or give `--date`
for one run.

## 3. Check the image before trusting it: doctor

```sh
astrocrab doctor sky.fits
```

`doctor` prints one line per check. On this file the result is `Result: failures (5 ok, 0 warning, 1 fail, 2 not evaluable). Exit code 4`.
The failure is the missing date, the two "not evaluable" are saturation (no `SATURATE` keyword) and the astrometry check, which needs a
reference list of stars (`--catalogue FILE`) or `--online`. Read the `limit:` lines: they say what a check cannot tell. See
[Image doctor](doctor.html).

## 4. Detect the sources

```sh
astrocrab detect sky.fits > sky.csv
```

```text
72 sources in part 0 (256 x 256); sky 0.00012012, noise 0.001162
```

The summary is on the standard error and the table in `sky.csv`: position in degrees and pixels, flux, S/N, width, shape and
`flags` (edge, saturated, blended, extended...). `detect` is made for stars and small galaxies. It is not a measurement of faint
extended light. See [Source detection](detect.html).

## 5. See the field in a page, offline

```sh
astrocrab view sky.fits --no-open -o sky.view.html
```

This writes one local HTML page with the image and the detections. The page makes no request. Open it in your browser, or try the
[saved example](view-example.html) of this very image. With a build that has the desktop window, `astrocrab view sky.fits` opens
the [desktop viewer](desktop.html) instead. The page marks nothing at first: use **Marks** to show layers, zoom with `+`, `-`, and
choose a source by name or by click. Clicking never decides for you when several sources are near.

With two WCS images, add `--overlay reference.fits` to the view command. Select a detection and read **Other exposures**. The [worked example](view.html#reproduce-a-two-night-example) shows how a missing peak can still have a measurable flux.

## 6. Identify one source

Choose d6, a detection with no flags, at pixel 50.263, 34.660 (the first pixel of a FITS image is 1,1):

```sh
astrocrab identify sky.fits --pixel 50.263 34.660 --report d6.json
```

```text
Source   One source (d6) 0.00 pixels (0.00") from the pixel: S/N 12.1, width 6.22 pixels.
Query    150.1056981 +2.1931705 +- 0.5027" (the centre measured in the image); sent to the services: yes

IDENTIFIED: ned lists it as G
Warning: no answer from essential services: simbad

Coincidence group 1 (entries within 1.38" of each other; a coincidence of positions, not an identity):
  ned          COSMOS 1622959               G                         0.15" from the position asked
  ned          COSMOS 1622958               G                         1.42" from the position asked
  legacy       10995476912415583            REX                       0.08" from the position asked
  delve        10587700180574               -                         0.15" from the position asked
```

Excerpt of a run on 26 December 2026. The command exited with **3**: some services did not answer (SIMBAD and Gaia), so the answer
is **partial**. The match with NED stands, but "nothing listed" from a service that did not answer would mean nothing. Read the
**Services** line: it separates services that covered the place and listed nothing, those that did not cover it and those that gave
no answer. Missing coverage is never evidence of a new object.

Note what the groups say. NED lists two different objects: COSMOS 1622959 at 0.15 arcseconds and COSMOS 1622958 as the second entry, 1.42 arcseconds away. They are not
aliases. The report prefers the galaxy that is geometrically closest in galaxy radii and says that this is not a physical
identification. **Nearest is not the same as matched**: the nearest listed object is a candidate, and a coincidence of positions is
not an identity. See [Identify a pixel](identify.html).

## 7. Date, observatory and WCS

Objects that move need the time and the place of the observation. Give them in the command, not in a guess:

```sh
astrocrab identify field.fits --pixel 812.4 640.1 --date 2026-03-14T03:00:00Z --observatory 568
```

The date you give is reported as "supplied by you", not as read from the file. If the WCS is off by a few arcseconds, every
position is off with it: `--wcs-error ARCSEC` adds that systematic error, and `doctor --catalogue stars.csv` or `doctor --online`
compares the WCS with catalogued stars. See [Observing workflows](workflow.html#verify-the-frame).

## 8. Mark and export the field

```sh
astrocrab annotate sky.fits --report r.json --png marks.png --ds9 marks.reg --siril marks.csv --votable marks.vot
```

The output ends with the number of marks (here 64 detections, 56 with one catalogue object within 1.0 arcsecond, 78 catalogue-only
and 24 ambiguous) and the line `1 DID NOT ANSWER: the list is incomplete`. Exit code 3 again. The PNG shows what is detected, what
only a catalogue lists and what cannot be told apart. See [Annotate & export](annotate.html) and [Other programs](interchange.html).

Then open the field with what you saved:

```sh
astrocrab view sky.fits --catalogue r.json --identify d6.json --no-open -o sky.view.html
```

## 9. Compare with a public survey, no DS9 needed

```sh
astrocrab cutout sky.fits 150.1056981 2.1931705 --size 20 -o cut.png
```

The PNG shows your image on the left and the same place in a public survey on the right, same scale and north up. For this file the
survey is Legacy Surveys DR10, band r, 2013 to 2021, and the command says that the filter of your image is not known, so the closest
band was taken. If the surveys cannot be asked, the exit code is 3. See [Cutouts](cutout.html).

## 10. Independent references and next steps

A result is stronger when something independent agrees. Use another exposure, another band and another reference:

- Two exposures of the same sky: [compare with a reference](compare.html), with the [synthetic pair](examples.html) to see a measured
  residual and the negative control.
- Several dated exposures: [moving objects](moving.html).
- Other programs: [Siril, PixInsight, DS9, TOPCAT, Aladin, Gnuastro, Astropy, N.I.N.A.](interchange.html).
- Reviewing a deep field with care: [the limits of subtraction and catalogues](compare.html#limits).

Not finding a catalogue entry, or one residual in one exposure, does **not** make a discovery. It means: check the date, the WCS,
the coverage, a second exposure and a reference of another night.
