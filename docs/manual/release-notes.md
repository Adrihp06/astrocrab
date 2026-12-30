## 0.7.12 · Finding faint stars and controlling diffuse masks

This release brings together the 0.7.1 through 0.7.11 development milestones below. From the desktop viewer you can solve a field, compare surveys and review evidence across exposures.

- [detect --sensitive](detect.html) lowers the starting threshold and checks compact elongated sources for a second star. Inspect blended detections, especially around extended objects.
- [deep --conservative](deep.html) raises the starting threshold and limits how far marginal regions spread. It misses some faint structures. Compare the two masks before drawing conclusions.

Both options are off by default. Existing viewer sessions and commands keep their previous detection settings.

## 0.7.11-dev · Measure a candidate across images

**Discover** and **Other exposures** show signed aperture flux and a local 5σ limit for each usable position. Calibrated layers can also show aperture and limiting magnitudes. [Evidence grades](view.html#local-depth-and-evidence) explain which observations support a repeat, may be too shallow or merit a closer look. The desktop selection export includes the measurements and reasons. Both builds can generate an offline comparison page.

**Solve** carries more calibration and exposure metadata into its FITS output. Recreate an older solved image from its original if it lost those headers.

## 0.7.10-dev · Check a candidate across exposures

Select a source in [Discover](field.html#discover) to see independent detections, angular offsets and coverage in each comparison layer. Save the [desktop comparison](desktop.html#check-a-candidate-and-resume-later) with Ctrl+S or keep a [browser bookmark](view.html#save-a-browser-comparison) beside the offline page. Both restore the selected position and active layer without fetching new cutouts.

## 0.7.9-dev · Compare surveys and epochs

Open **Compare** in the [desktop viewer](desktop.html) and drop a FITS file. Slide across the field or blend two bands. Choose another exposure without moving the image. [Save an offline comparison](view.html#compare-surveys-and-epochs) with `view --overlay` or request a public cutout explicitly with `--survey`. The WCS supplies the alignment. Measurements stay on the primary exposure.

## 0.7.8-dev · Checking the field before review

[Discover](field.html#discover) ranks compact detections without nearby catalogue entries. Inspect candidates and reasons for holding other detections in the [viewer](field-guide.html), a saved HTML page or the field report. The plate check compares header coordinates and fitted positions with separate reference stars. Conflicting checks block the list. The [practice field](../examples/field.zip) includes three synthetic catalogues with declared query cones.

## 0.7.7-dev · From pixels to catalogues

Open [Field](field-guide.html) with **G**. Fit sky coordinates from one to eight overlapping reference exposures, a star catalogue or local sky indexes. Test the resulting plate against separate catalogue positions. Check residuals on withheld stars, blink a reference against the target, and inspect nearby records across the image. Save the associations, uncertainties and coverage for offline review. **Q** looks up one selected location. An optional wider search includes VizieR and registered VO cone services.

[Tools](view-actions.html) brings FITS checks, low surface brightness measurements, subtraction, cutouts, annotation and export into the same window. Use [solve](solve.html) and [field](field.html) for the corresponding plate solution and full-frame measurements in a script. The changes also correct the angular pixel scale close to the celestial poles.

The [desktop viewer](desktop.html) can load a full measurement plane of up to 64 million pixels from a region preview. Fitting supports gzip and reversibly compressed tiles. **Open saved** checks earlier field and point answers against the displayed FITS. Save a point query as JSON, HTML or Markdown.

## 0.7.6 · Large FITS images

The native viewer opens [large images](large-images.html) by region. To inspect a known position at the original scale, run `astrocrab view mosaic.fits --center 6250,7500 --zoom 1 --window --offline`. Use `--full` for detection over the whole image if memory permits.

## 0.7.5 · Review a night in one window

Open [Observatory](observatory.html) with **O** to scan a folder against a local catalogue, step through candidates, plot a relative light curve, compare an earlier exposure and inspect a motion track. Save decisions locally and export a report per object. For automated checks, [read the difference cutouts](stamps.html) with their signs, uncertainty and masks.

## 0.7.4 · Faint structure across exposures

[Combine a field](deep.html#test-a-faint-patch-across-exposures) with two disjoint exposure groups. Check how a patch changes with the fitted sky and stellar wings. Measure limits on the angular scale of interest, test synthetic source recovery and inspect both signs of candidate stream segments.

## 0.7.3 · Calibrate and combine exposures

[Calibrate and stack](stack.html) with individual master files. Select sharp frames, weight contributions, reject positive outliers and drizzle dithered exposures with a separate weight map. [Restore](restore.html) can estimate its Gaussian width from isolated stars. Its output remains for display only.

## 0.7.2 · Review candidate hosts

[Review a saved answer](host.html) with local completeness tests and spectra. The local and HTML viewers distinguish unavailable catalogues from unknown footprints. A geometric preference cannot establish a physical association.

## 0.7.1 · Image detail and stacking

Use the [desktop build](install.html#build-a-checkout) for the window. Both builds support stacking, restoration and offline HTML export.

* [View](desktop.html) keeps original pixels when you zoom, offers ZScale and manual limits, and adapts Auto to a bright disk.
* [Stack](stack.html) aligns a sequence, combines exposures and writes the number of contributing samples at every position.
* [Restore](restore.html) previews an unsharp mask or damped Richardson–Lucy and keeps unfiltered samples in a second HDU.

## 0.7.0 · Observing runs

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
