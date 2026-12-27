## 0.7.1-dev · Local build

Build the working tree with `cargo build --release --locked --features desktop`. Use `target/release/astrocrab`
for these examples. Without `desktop`, both processing commands and the offline browser export are available.

* [View](desktop.html) keeps original pixels when you zoom, offers ZScale and manual limits, and adapts Auto to a bright disk.
* [Stack](stack.html) aligns a sequence, combines exposures and writes the number of contributing samples at every position.
* [Restore](restore.html) previews an unsharp mask or damped Richardson–Lucy and keeps unfiltered samples in a second HDU.

## 0.7.0 · Published version

Astrocrab 0.7.0 adds three local commands for working with an observing run. Start with the [five-frame exercise](night.html). It takes a star from a missing catalogue entry to a measured change in brightness.

## From an image to a series

| Question | Command | Guide |
| --- | --- | --- |
| Is the source in the next exposure? | `astrocrab view night --offline` | [Blink two frames, adjust contrast and save a session](series.html) |
| What repeats without a match? | `astrocrab investigate night --catalogue catalogue.csv --review` | [Review evidence, motion and coverage](investigate.html) |
| When did its brightness change? | `astrocrab photometry night --sky 150 2 --references comparison.csv --radius 5` | [Choose comparison stars](photometry.html) |
| Where is the low surface brightness light? | `astrocrab deep diffuse.fits --report light.json` | [Inspect both signs and the mask](deep.html) |

Desktop builds open a native window and can step through a folder. The browser export remains a single file for one image. Both display saved diffuse footprints. For a live catalogue check, select a position and press Q in the desktop viewer. [Privacy and saved data](operations.html#network-and-privacy) covers what stays on the computer.

## Position and image quality

- The image tools support explicit FITS extensions and cube planes. HDUs start at zero and planes at one. Use the same slice throughout a workflow. Subtraction stamps and exported maps retain the celestial transform. Unsupported axis coupling or units stop a sky calculation.
- [Proper motion](epochs.html) can move stars to the observation epoch. Check the date and motion units. [Doctor](doctor.html) reports residuals on reserved pairs when enough references are available.
- [Compare](compare.html) can test a spatially varying kernel with `--spatial-psf`. This option is off by default. It falls back to the global fit when stars are sparse or the local solution fails validation. Inspect the separate calibration and depth warnings.
- The [FITS reader study](reader-latency.html) separates a new allocation from repeated reads. It covers compressed and uncompressed images, partial reads, reader memory and first display. An upper tail remains on large uncompressed images.

## What to check before reporting a candidate

A repeated source can be missing from a shallow catalogue. A missing service can leave the question open. A bright residual can reflect an imperfect reference. Compare the images, dates, depth and masks before assigning a name or interpreting a flux.

The [field results](science-validation.html) include failed fits and lost light. Test backgrounds came from SDSS, ZTF and WISE. The WISE mask severely limited clean recovery. The [host trial](science-validation.html#how-much-does-catalogue-coverage-matter) shows why even a strong association needs a check against independent evidence. The [test protocol](science-controls.html) was fixed before these measurements.

## Integrations and requirements

Use `annotate` to export a Siril list, DS9 regions, a Gnuastro table, VOTable or ECSV. The [interchange table](interchange.html#what-was-run) lists the versions exercised with files and the applications tested directly. PixInsight and N.I.N.A. have example integrations. Their host applications were not run for this release. Aladin can receive a SAMP image without returning an acknowledgement.

## Updating from 0.6.3

Use [the seven packages or Cargo](install.html). Five packages have the desktop window. The two Linux musl builds work without a graphical environment. With Cargo, supply `--features desktop` for the window. Run `astrocrab --version` after installation.

The [command reference](cli.html) includes both variants. In addition to the three new commands, the help changed for `detect`, `identify`, `annotate`, `view`, `doctor` and `compare`. If a script uses selected image extensions, review its part and plane arguments. Check [output formats](formats.html) and [exit codes](operations.html#exit-codes) before batch use.

Earlier versions and their checksums remain available in the [release archive](https://github.com/Adrihp06/astrocrab/releases).
