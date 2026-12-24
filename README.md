<div align="center">

<img src="assets/logo.svg" width="320" alt="Pixel art of the Crab Nebula in the shape of a crab, with its pulsar in the centre">

# astrocrab

**Is this object in the sky already known?**

One command asks the world's public astronomical databases and tells you what it is,
who lists it, and which sources could not answer.

[![CI](https://github.com/Adrihp06/astrocrab/actions/workflows/ci.yml/badge.svg)](https://github.com/Adrihp06/astrocrab/actions/workflows/ci.yml)
[![Source health](https://img.shields.io/github/issues/Adrihp06/astrocrab/source-health?label=broken%20sources&color=orange)](https://github.com/Adrihp06/astrocrab/labels/source-health)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Unsafe: forbidden](https://img.shields.io/badge/unsafe-forbidden-success.svg)

</div>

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

You have a strange point of light. Before calling it new, you need to know that nobody has it. That
means many archives, each with its own format, and one trap: **a server that fails looks just like a
server that found nothing.**

- **A failure is never "not found".** Broken, cut or unexpected answers are reported as failures.
- **29 main sources, most in under 10 seconds**: stars, variables, galaxies, active nuclei, supernovae, transients,
  exoplanets and asteroids, from radio to X-rays.
- **About 3,000 catalogues with `--all`**: every VizieR table that covers the point and every position service in
  the Virtual Observatory registry.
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
astrocrab region 210.8 54.35 --radius 15m --type supernova
astrocrab batch positions.csv > answers.jsonl          # many at once: RA,DEC,NAME,ERROR,DATE,OBSERVATORY
astrocrab image photo.fits                             # where a FITS image looks at, and when
astrocrab batch pixels.csv --image photo.fits          # detections of that image: X,Y,NAME,ERROR
astrocrab sources                                      # the sources and their health
```

Add `--json` to any of them to use it from another program, and `--date` with the date of the
observation: without it today is used, and asteroids will not be where they were. For the closest
ones the place counts too: `--observatory 950`, with your [IAU code](https://www.minorplanetcenter.net/iau/lists/ObsCodesF.html).

**Types:** `supernova`, `transient` (supernovae included), `star` (variables included), `variable`,
`galaxy` (active nuclei included), `active-nucleus`, `exoplanet`, `solar-system`.
`--type` only hides results: every source is still asked and the verdict does not change.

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

### Verdicts

| Verdict | Meaning |
|---|---|
| `identified` | some source says what it is |
| `listed` | it is in catalogues, unclassified |
| `uncertain` | sources disagree, or the match is marginal or ambiguous |
| `not_found` | every essential source answered and none has it |
| `inconclusive` | no clear match, and some essential source failed or has not answered yet |

A galaxy does not explain a supernova away: it is named as its host.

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
disc. If two galaxies compete, it says that none is clear.

## How often is it right?

With known objects moved by a small random error, and SIMBAD down that day:

| | Right |
|---|---|
| Supernovae | 80 of 80 |
| Galaxies and quasars | 60 of 60 |
| Variable stars, cataclysmic ones included | 49 of 50 |
| Asteroids (0.5.0) | 30 of 30 |
| White dwarfs, as stars | 15 of 20 |
| Host galaxy of a supernova | 71 of 75 |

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

The reader inside is a library of its own, [crabfits](crabfits): images, every tile compression and tables, checked bit by
bit against CFITSIO and several times faster than it in our tests.

## Privacy

Servers receive the position, the radius and, for asteroids, the date and the observatory code. `find` also sends the name you type.
TNS and the exoplanet list are searched in local copies. If your computer cannot resolve a server name, Cloudflare's
public DNS is asked for that name only. Some registry services, used only with `--all`, have no HTTPS.

## Credits and license

The code is under the [MIT license](LICENSE). The data belong to their authors: cite each catalogue and
service you use. Astrocrab is not affiliated with any of them.
