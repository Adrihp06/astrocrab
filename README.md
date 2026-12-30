<div align="center">

<img src="assets/logo.svg" width="320" alt="Pixel art of the Crab Nebula in the shape of a crab, with its pulsar in the centre">

# astrocrab

**Is this object in the sky already known?**

Inspect a FITS image, check sources against public catalogues and follow changes across exposures. Measurements run locally.

[![CI](https://github.com/Adrihp06/astrocrab/actions/workflows/ci.yml/badge.svg)](https://github.com/Adrihp06/astrocrab/actions/workflows/ci.yml)
[![Source health](https://img.shields.io/github/issues/Adrihp06/astrocrab/source-health?label=broken%20sources&color=orange)](https://github.com/Adrihp06/astrocrab/labels/source-health)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Unsafe: forbidden](https://img.shields.io/badge/unsafe-forbidden-success.svg)

</div>

[Manual](https://astrocrab.adrihp.dev/manual/) · [Downloads](https://astrocrab.adrihp.dev/) · [Five-frame exercise](https://astrocrab.adrihp.dev/manual/night) · [Build the manual](docs/site.md)

[Astrocrab 0.7.12](https://github.com/Adrihp06/astrocrab/releases/tag/v0.7.12) includes field solving, survey comparisons, candidate review and two optional detection modes. Try [detect --sensitive](docs/detect.md) for faint stars and close pairs, or [deep --conservative](docs/deep.md) for a smaller diffuse-light mask. See the [release notes](docs/manual/release-notes.md).

Build the CLI and [desktop viewer](docs/view-native.md) locally.

```sh
cargo build --release --locked --features desktop
./target/release/astrocrab view site/sky.fits --window --offline
```

* [Solve the field](docs/solve.md) with a reference image, star list or local sky index. Press **G** to [match the entire image](docs/field.md) and **A** for [image tools](docs/view-actions.md). Use [Discover](docs/field.md#discover) to review unmatched compact sources after checking the plate and coverage. Try the [practice field](site/examples/field.zip) offline.
* Compare epochs and filters on the same sky grid. Open **Compare** and drop a second FITS, or use `astrocrab view first.fits --overlay second.fits --offline`. [Save an interactive comparison](docs/view.md#compare-surveys-and-epochs) for the browser.
* [Measure a candidate across exposures](docs/view.md#local-depth-and-evidence). Select a source in **Discover** to compare signed flux, local 5σ limits and possible counterparts. Each layer explains its evidence grade.
* [Review a night](docs/observatory.md) with a local catalogue, reference images, light curves and tracks. For [large FITS images](docs/large-images.md), the window reads visible regions on demand.
* [Calibrate and combine exposures](docs/stack.md), [inspect fine detail](docs/restore.md) and [test diffuse light](docs/deep.md) in separate groups of exposures.
* [Review host evidence](docs/host.md), [read residual cutouts](docs/stamps.md) and [verify the source packages offline](docs/distribution-local.md).

In 0.7.0 you can [blink a series](docs/series.md), [check a candidate](docs/investigate.md),
[measure changes in brightness](docs/photometry.md) and [look for faint diffuse light](docs/deep.md).
See [field tests and limits](docs/science-validation.md) and [one-thread FITS measurements](docs/reader-latency.md).

```console
$ astrocrab look 187.27792 2.05239
IDENTIFIED: vsx lists it as AGN

Matches
  vsx         3C 273                         AGN                            0.00"  chance 0.9%
  milliquas   3C 273                         QRX                            0.02"  chance 2.0%
  simbad      3C 273                         BLL                            0.02"  chance 0.1%
  ned         3C 273                         QSO                            0.02"  chance 0.2%
  ...
```

The name joins **astro** and the **crab**: Ferris, the mascot of Rust, and the Crab Nebula, first entry of Messier's
catalogue and what is left of the supernova of 1054.

## Why

When an unfamiliar source appears, a catalogue search can help decide what to check next.
Astrocrab distinguishes an empty result from a failed request and keeps the evidence for review.
Catalogues have different sensitivities and footprints. A missing entry cannot establish a discovery.

- **A failure is never "not found".** Broken, cut or unexpected answers are reported as failures.
- **30 main sources, most in under 10 seconds**: stars, variables, galaxies, active nuclei, supernovae, transients,
  exoplanets and asteroids, from radio to X-rays.
- **About 3,000 catalogues with `--all`**: every VizieR table that covers the point and every position service in
  the Virtual Observatory registry.
- **It explains its failures.** What failed, why, whether it will pass, what it costs you, and since when.
- **It watches itself.** Each main source is tested against a known object and a known gap in the sky.
- **Light.** One binary, no database to install, no accounts, no API keys.

## Install

Download it for Linux, macOS or Windows from [the latest release](https://github.com/Adrihp06/astrocrab/releases/latest),
or with a recent [Rust](https://rustup.rs):

```sh
cargo install --git https://github.com/Adrihp06/astrocrab
```

## Use

```sh
astrocrab look 210.91067 54.31165                      # degrees
astrocrab look 19:25:27.91 +42:47:03.7 --error 0.5     # sexagesimal, error in arcseconds
astrocrab look 210.91067 54.31165 --type supernova     # show only one kind
astrocrab look 187.27792 2.05239 --all                 # every catalogue there is
astrocrab find "SN 2023ixf"                            # by name
astrocrab region 210.8 54.35 --radius 15m --type supernova   # everything of a kind in a circle
astrocrab batch positions.csv > answers.jsonl          # many at once: RA,DEC,NAME,ERROR,DATE,OBSERVATORY
astrocrab image photo.fits                             # where a FITS image looks at, and when
astrocrab batch pixels.csv --image photo.fits          # detections of that image: X,Y,NAME,ERROR
astrocrab unknown objects.cat --image photo.fits --observatory I41   # what nobody explains, from a table of SExtractor, Gnuastro...
astrocrab cutout photo.fits 50.369096 18.055963 -o check.png       # compare with a public survey
astrocrab detect photo.fits > sources.csv              # find the stars and small galaxies of an image: no network
astrocrab identify photo.fits --pixel 50 35 --report r.html   # what is at a pixel: measure it, ask the services, write a report
astrocrab local match < positions.jsonl                # thousands at once, against the local copies only: no network
astrocrab local transits < signals.jsonl               # known planets and TESS candidates by TIC, period and epoch: no network
astrocrab sources                                      # the sources and their health
astrocrab log                                          # what has been failing lately, and why
```

Add `--json` to any of them to use it from another program, and `--date` with the date of the
observation: without it today is used, and asteroids will not be where they were. For the closest
ones the place counts too: `--observatory 950`, with your [IAU code](https://www.minorplanetcenter.net/iau/lists/ObsCodesF.html).

**Types:** `supernova`, `transient` (supernovae included), `star` (variables included), `variable`,
`galaxy` (active nuclei included), `active-nucleus`, `exoplanet`, `solar-system`.
`--type` only hides results: every source is still asked and the verdict does not change.

### A region

`region` lists the objects of the types you choose in a circle: a centre and a radius (`30s`, `15m` or `1.5d`: arcseconds, arcminutes or
degrees). It asks only the sources that can recognise those types, and says so if any of them failed, because then the list is incomplete.
The same object in several sources is one entry.

### No waiting for the slow ones

After 10 seconds, `look` shows what it has, names the sources that are still running, and prints the full answer
when they finish. Choose the time with `--partial 5`, or wait for everything with `--partial 0`. With `--json` and in
`batch`, `--partial` writes one JSON object per line: `complete` is `false`, and `pending` names the missing
sources, until the last one.

### Many detections of one image

`batch` puts together the positions that are close (up to 8') and share their date, and asks most sources once for the whole
field. 40 detections took between 45 and 99 seconds, and in 596 comparisons the answers were the same as one by one.

`--image` turns pixels into coordinates and takes the date from the header. It reads the headers only, so
the size of the image does not matter (a `.fits.gz` has to be unpacked whole). The image must be solved (WCS): TAN, SIP and TPV projections, `.fits`, `.fits.fz` and `.fits.gz`.

It also reads the [tables](docs/tables.md) of SExtractor, Gnuastro and any other program that names its columns, in FITS or text, and says which columns it took.

### What nobody explains in an image

`astrocrab unknown` takes such a table, with up to thousands of detections, and shows only those that nobody explains. Apart from them, and never mixed, those that
could not be known because an essential source failed. It asks for the whole image at once, so 2,000 detections of a real one took about 150 requests and 40 to 100 seconds.
Six were left, and all six were cosmic rays: **what nobody has is not a discovery**. The whole contract, and what it can miss: [unknown](docs/unknown.md).

Use [cutout](docs/cutout.md) to compare a detection with the same place in a public survey. It also reads the list from `unknown --json`.

Use [identify](docs/identify.md) to go from a pixel of an image to a measured source and what the catalogues say about it, with a report in HTML, Markdown or JSON. `look --report` writes the same kind of report from a position.

Open an image with `astrocrab view photo.fits`. A desktop build opens a [native window](docs/view-native.md).
To share a field without installing a viewer, write a self-contained [browser page](docs/view.md).
The page supports zoom, pan, source selection and inspection of saved catalogue entries offline.

### Solve and match a field

Open the desktop viewer and press **G**. Drop one or more overlapping reference exposures or a CSV star catalogue. If the image already has sky coordinates, **Query whole field** can retrieve reference stars and catalogue records. Clicking a detection shows the saved rows, separations and coverage. Use **Q** for a fresh point query. The original exposure stays intact.

From the extracted `field` practice folder, run

```sh
astrocrab view target.fits --analyse --offline --catalogue atlas.csv --catalogue infrared.csv --catalogue blue.csv
```

For the CLI equivalent, run

```sh
astrocrab solve target.fits --catalogue atlas.csv --offline --output solved.fits --report solution.json
astrocrab field solved.fits --solution solution.json --offline --catalogue atlas.csv --catalogue infrared.csv --catalogue blue.csv --report field.json --csv pairs.csv
astrocrab view solved.fits --field-report field.json --no-open -o field.html
```

Inspect held-out errors and coverage before using the associations. A missing match gives no assurance that an object is new.

### Inspect a bright object or a faint field

```sh
astrocrab view photo.fits --stretch zscale --offline
astrocrab view photo.fits --limits 100,4000 --center 512,490 --zoom 3 --offline
astrocrab view photo.fits --offline --no-open -o field.html
astrocrab stack first.fits second.fits third.fits --align stars -o field.fits
astrocrab restore field.fits --method unsharp --fwhm 3 -o detail.fits
```

Press `1` for one image pixel per physical display pixel. Choose **Display** to change the brightness range and **Process**
to preview a filter or combine exposures in a folder. The filtered FITS has two images. HDU 0 is for display.
HDU 1 contains unfiltered float32 values. Keep the original exposures for measurements.
See the [pixel checks, processing controls and timing method](docs/imaging-checks.md).

To take marks and tables to other programs (Siril, PixInsight, DS9, TOPCAT, Aladin, Gnuastro, Astropy, N.I.N.A.) or to click in DS9 and get a report, see [interchange](docs/interchange.md), which also says what was tested in the application and what only as a format.

`astrocrab detect` finds the sources of an image by itself, in 0.1 to 2 seconds for 9 million pixels: position and its error, flux, size, shape and warnings.
It is made for stars and small galaxies, not for faint extended light: [detect](docs/detect.md).

### Thousands of positions, without telling anybody

`astrocrab local match` compares positions with the copies of TNS and of the confirmed exoplanets kept on your computer. It uses no
network at all and writes nothing: 10,000 positions take about half a second. `astrocrab local update` downloads what is new, and sends no position.

```console
$ echo '{"id": "a", "ra": 210.91067, "dec": 54.31165}' | astrocrab local match
```

It writes a header with the state of each copy, and then one JSON line for each line read. For each source, the status is `found`, `absent`,
`incomplete`, `stale` or `error`. Only those two catalogues have a copy: **`absent` says nothing about Gaia, SIMBAD, variable stars or any
other**. The whole contract: [local match](docs/local-match.md).

With `--known-at 2026-12-21T00:00:00Z` it says instead what TNS had **received** by then, and keeps apart what was not known yet:
[known at](docs/known-at.md).

`astrocrab local transits` does the same for signals of TESS stars: it lists the confirmed planets and TOIs of a TIC, false positives included, and compares
their periods and epochs with yours. It gives evidence, not a verdict: [local transits](docs/local-transits.md).

### Verdicts

| Verdict | Meaning |
|---|---|
| `identified` | some source says what it is |
| `listed` | it is in catalogues, unclassified |
| `uncertain` | sources disagree, or the match is marginal or ambiguous |
| `not_found` | every essential source answered and none has it |
| `inconclusive` | no clear match, and some essential source failed or has not answered yet |

A galaxy does not explain a supernova away: it is named as its host.

### When something fails

The answer always says which sources failed and what that means for you:

```console
What failed: 1 of 30 sources

  skybot (SkyBoT (asteroids and comets), France)
    What happened  the service answers that it is failing
                   - ssp.imcce.fr: SkyBoT could not compute: [...] Connection closed (32.3 s)
    What to do     It usually comes back by itself: try again later
    Since when     this is the first failure; it last answered on 2026-12-24 11:32 UTC
    What it means  it is essential (skybot): without it, "not found" can never be the answer
```

- **`--verbose`** tells every request as it ends: server, result, size and time.
- **`astrocrab log`** sums up the last 30 days: how often each source answers, how long it takes, its usual problem and
  since when it has been failing. `astrocrab log simbad` lists its failures one by one, with every address that was tried.
- **`--json`** has the same in `failure` and `attempts`. `failure.problem` is a fixed code (`timeout`, `page_gone`,
  `server_error`, `unreadable`...) and `failure.temporary` tells whether it is worth trying again.
- If nothing at all answers, it says that the problem is your connection, and does not blame the sources.

The log stays on your computer for 90 days and does not keep the positions.

### Could it be a coincidence?

```console
  tns         SN 2023ixf                     SN II                          0.01"  chance 0.1%
  panstarrs   173172109125834198             -                              4.13"  chance 70%     (nearby)
```

`chance` is the probability that something of that catalogue and type is this close with no relation at all, judging by how
many it has around that point. In JSON it goes from 0 to 1. It does not change the verdict: where to draw the line is up to you.
It looks at one catalogue at a time, and several catalogues of the same faint star are not independent proofs.

### Host galaxy

```console
Host galaxy
  NGC5457                          262.66"  0.30 of its radius  z=0.0008  (sga, pgc, glade)
```

The nearest galaxy is often the wrong one: a big galaxy far away beats a tiny one next to the light. So
distances are measured in radii of each galaxy, along the direction of the light and following the tilt of its
disc. Pieces that surveys take for galaxies are left out. If two galaxies compete, nobody measured the best one or a key source failed,
it says that none is clear, and why (`doubt` in JSON).

## How often is it right?

With 340 random positions, each moved by a small random error (0.6.0, December 2026):

| | Right |
|---|---|
| Supernovae | 80 of 80 |
| Galaxies and quasars | 60 of 60 |
| Asteroids | 30 of 30 |
| Variable stars, cataclysmic ones included | 46 of 50 |
| White dwarfs, as stars | 17 of 20 |

The host galaxy has a test of its own, with 300 supernovae that the rule had never seen:

| | Right | 95% interval |
|---|---|---|
| Most likely host | 281 of 300 | 90 to 96% |
| The same, when it says it is sure | 269 of 272 | 97 to 99.6% |

Most of those galaxies are near and bright. With small and faint ones it fails more.

Method, empty places and limits: [benchmark](docs/benchmark.md).

## Sources

| | |
|---|---|
| **Everything** | SIMBAD, NED |
| **Transients** | Transient Name Server, ALeRCE (ZTF and Rubin alerts), ZTF DR24 |
| **Solar system** | SkyBoT, and JPL when it fails or is late |
| **Stars and variables** | Gaia DR4 and DR3, VSX, GCVS, LAMOST DR5 |
| **Exoplanets** | NASA Exoplanet Archive |
| **Galaxies and active nuclei** | GLADE+, PGC/HyperLEDA, Siena Galaxy Atlas, Milliquas |
| **Optical surveys** | Pan-STARRS1, SDSS DR16, SkyMapper DR4, Legacy Surveys DR10, DELVE DR2, Euclid DR1 |
| **Infrared** | AllWISE, 2MASS, AKARI |
| **X-rays** | Chandra, XMM-Newton, eROSITA |
| **Radio** | RACS-mid (ASKAP) |

`--all` takes around ten minutes. In a full run on 3C 273 (December 2026), 2,978 of 3,077 catalogues
answered; `--json` names each one that did not. Those records are not vetted one by one, so alone they
give at most `uncertain`.

### Add or fix a source

A source is a small [TOML file](sources). Put yours, or a corrected copy, in
`~/.config/astrocrab/sources/`: no need to compile.

## When a source changes

`astrocrab check` tests every main source. If the format or the data change, the source is quarantined and its
silence stops counting. `--rotate 100` also tests 100 registry services in turns.
It exits with `0` if all is well, `3` after a temporary outage and `4` if a source is quarantined.

To run it every day with systemd:

```sh
cp systemd/astrocrab-check.* ~/.config/systemd/user/
systemctl --user daemon-reload && systemctl --user enable --now astrocrab-check.timer
```

This project runs it daily and [opens an issue](https://github.com/Adrihp06/astrocrab/labels/source-health)
for each quarantined source, which closes itself on recovery ([script](scripts/daily-check.sh)).

## Limits

- It says whether something is **catalogued**, not whether it is real. `not_found` is not a discovery.
- A galaxy that no source measured counts as a small one, so its supernovae can be given to a neighbour.
- Services that need an account, or only have a web page, are not asked.

The rest, and what was learned about each archive, is in the [design notes](docs/design.md).

## Reading FITS from Rust

The [crabfits library](crabfits) reads images, compressed tiles and tables.
For a sequence of exposures of the same size, use `read_into` to reuse a
pixel buffer. The [one-thread measurements](docs/reader-latency.md) report
timings by format and include checks against CFITSIO.

## Privacy

Servers receive the position, the radius and, for asteroids, the date and the observatory code. `find` also sends the name you type.
TNS and the exoplanet list are searched in local copies, and `local match` uses nothing else and no network. If your computer cannot resolve a server name, Cloudflare's
public DNS is asked for that name only. Some registry services, used only with `--all`, have no HTTPS.

## Credits and license

The code is under the [MIT license](LICENSE). The data belong to their authors: cite each catalogue and
service you use. Astrocrab is not affiliated with any of them.
