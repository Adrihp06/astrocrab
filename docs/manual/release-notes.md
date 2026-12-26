Astrocrab 0.6.3 adds eight commands to the 0.6.2 line and a desktop window for `view`. This page is ordered for use: practical cases first, then
the scientific limits that go with them, then the integrations and what each one needs. Every command and option below is checked against the
command line of this release in [the command reference](cli.html). Differences from the public 0.6.2 build are listed at the end.

## Practical cases

| You want to | Use | Page |
|---|---|---|
| Know whether a FITS file is fit to analyse (file, date, scale, WCS, stars, saturation) | `doctor` | [Image doctor](doctor.html) |
| Say what is at one pixel, with a report | `identify` | [Identify a pixel](identify.html) |
| Click a source in DS9 and identify it | `identify --ds9` | [Other programs](interchange.html#ds9) |
| Mark detections and catalogue objects in a PNG, SVG, CSV, DS9 regions, VOTable, ECSV or Gnuastro table | `annotate` | [Annotate & export](annotate.html) |
| Look at a field and pick a source, offline | `view` | [Browser page](view.html), [Desktop viewer](desktop.html) |
| See your place beside a public survey, same scale | `cutout` | [Cutouts](cutout.html) |
| Find what moves between dated exposures | `moving` | [Moving objects](moving.html) |
| Subtract a reference and measure what is left | `compare` | [Compare](compare.html) |
| Send a table, image or position to TOPCAT, Aladin or DS9 | `samp` | [Other programs](interchange.html#topcat-aladin-and-samp) |

Start with the [guided tutorial](guide.html), and try [simulated examples](examples.html) of `compare` and `moving` with their expected output.

## Scientific limits

- A result is a **measurement**. A residual in `compare` or a track in `moving` is a candidate for review, never an identification or a discovery.
- "Not listed" is not "absent". A service that did not answer, or that does not cover the place, is reported apart and never turned into a
  missing object. Commands that depend on services exit with 3 if some could not answer.
- A coincidence of positions is not an identity. Two objects listed within a few arcseconds stay two rows.
- `compare` tests only what lies inside the pixels both images share and above its flux limit. The same exposure used twice is told, band
  declarations are never silent, and the negative residuals are a control that is not only noise.
- `moving` needs at least three dated exposures. A date is never guessed. Without a reference of sensor defects it says so.
- `doctor` compares the WCS with a reference list of stars. The reference is not the truth, and proper motion is not applied.
- `detect` is made for stars and small galaxies, not for faint extended light.

Read [reviewing a field with care](workflow.html#review-a-deep-field-with-care).

## Integrations and requirements

"Format" means the file was parsed back by our tests or by a library against its specification. "Application" means the program
really ran on the output. The full table is in [Other programs](interchange.html#what-was-run).

| Program | What Astrocrab gives it | Needs | Tested |
|---|---|---|---|
| Siril 1.4.6 | `annotate --siril marks.csv` | A plate-solved image, the GUI console | Application: 72 detections imported. A missing magnitude is shown as 0.0 |
| PixInsight | `AstrocrabMarks.js` with `annotate --csv` | PixInsight, the same image active | Not run in PixInsight (mock only) |
| SAOImage DS9 8.6 | `annotate --ds9`, `identify --ds9` | DS9, `xpaget` for the click | Application, on Linux |
| TOPCAT 4.10.3 | `annotate --votable`, `samp table` | A SAMP hub (TOPCAT runs one) | Application |
| Aladin 12.060 | `samp table`, `samp point`, `samp image` | A running Aladin | Application; `samp image` loaded the image but gave no acknowledgement within 30 s, with an independent SAMP client too |
| Gnuastro 0.23 | `annotate --gnuastro`, `batch` reads it back | `asttable` | Application |
| Astropy 8.0.3 | VOTable, ECSV and `astrocrab.py` helper | Python and Astropy | Application |
| N.I.N.A. | Script for External Script instruction | N.I.N.A. | Script logic only. The instruction inside N.I.N.A. and Windows were not run |

## Desktop viewer and downloads

`astrocrab view FILE.fits` opens a native window in the desktop builds. There are seven downloads: Linux x86_64 and ARM64 for desktop
(`unknown-linux-gnu`, Ubuntu 22.04, glibc 2.35), macOS Intel and Apple silicon and Windows x86_64 (desktop), and Linux x86_64 and ARM64
`musl` builds for terminals and servers, without a window. With Cargo, the desktop build adds `--features desktop`. See
[Install & update](install.html) and [the desktop viewer](desktop.html). The window is a viewer and does not classify.

## Changes from the public 0.6.2

Compared line by line against the recorded help of the development reference of 0.6.2, with the help of every command of this release.

- New commands: `identify`, `annotate`, `view`, `doctor`, `moving`, `compare`, `samp`. `cutout` was only in development for 0.6.2 and is now available.
- `look` and `find` gained `--report PATH`, which writes the answer as .html, .md or .json without changing the printed output.
- Every other existing command (`batch`, `unknown`, `image`, `detect`, `region`, `check`, `log`, `local`, `sources`) has the same options and help as before.
- `annotate` writes Siril CSV, DS9 regions, VOTable, ECSV, Gnuastro text and a 54-column CSV. `batch` reads Gnuastro tables.
- The FITS reader reads SIN and SIN-SIP projections (WISE images), checked against Astropy.
- `view` can open a native window in the desktop builds.
- `doctor` shows the old two-digit-year `DD/MM/YY` dates of 20th-century FITS files as a diagnostic and does not use them in any calculation. The other commands
  still try ISO dates and never guess a time.
- `compare` flags results from few common stars: with an unverified alignment (`--trust-wcs`) it reports `calibration_unverified`, `sensitivity.valid=false` and an uncertain scale,
  and a residual scatter between 0.25 and 0.6 warns of possible shared noise. See [compare](compare.html#limits).

Earlier notes: 0.6.2 is the public tag `v0.6.2`; its notes stay as published.
