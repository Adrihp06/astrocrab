# Single-frame tools in the FITS viewer

Open a FITS file or an exposure folder with the [desktop build](view-native.md). Press **A** or click **Tools**. Each run uses the open file, HDU, plane and thread count. Pan, zoom, stretch and inversion affect only the display.

```sh
astrocrab view night/ --window --offline --catalogue catalogue.csv
astrocrab view cube.fits --window --offline --part 1 --plane 2 --threads 4
```

These tools run locally even when the inspector allows queries. Q is disabled here. Use `--offline` to keep the whole window offline. The panel runs a fixed set of commands from the same Astrocrab binary. **Copy command** puts the corresponding command on the clipboard, quoted for a POSIX shell in the original working directory. Copying never runs it.

## Choose a measurement

- **Check** runs [doctor](doctor.md). Expand each check for evidence, limits and possible remedies. To test astrometry, supply a local table of reference stars. Inspect the fitted RMS and median east and north offsets of the WCS relative to the stars. Expand **Matched stars** to centre individual pairs. The default failure tolerance is one pixel. Enter an angular tolerance to change it. With no catalogue the astrometric comparison is unavailable.
- **Diffuse** runs [deep](deep.md) across the plane. Adjust the score and minimum footprint area. The automatic search uses several scales. To select a single width, use an odd number from 5 to 511 pixels, no more than half the shorter image axis. Orange shows positive footprints and cyan shows negative ones. Select a row by position, signed score and area. Inspect untested areas, negative controls and artefact flags before following up with another exposure.
- **Compare** runs [compare](compare.md). Enter or drop an independent local FITS exposure of the same field and band. HDU numbers start at zero and planes at one. **Search** sets the allowed WCS disagreement for matching stars. **Residual** is the significance threshold. Check registration, overlap and warnings. Orange circles mark positive residuals, brighter in the current frame. Cyan marks negative ones. Select a row to centre the residual and see its flags and nearby catalogue entries when available. Degraded subtraction, masking and incomplete coverage can all affect a result. A residual alone establishes neither a physical change nor a discovery.
- **Cutout** runs [cutout](cutout.md) with `--no-survey`. Choose a source in the inspector before opening Tools, select a measurement row or click a literal position in Tools. The outline follows the WCS for a square of 5 to 600 arcseconds. The PNG has north up, east left and a scale bar. Red stripes show missing data. Select a smaller area when the sampling limit is reached.
- **Export** measures the full field, including sources outside the viewport. Choose [full CSV, DS9 regions, Siril CSV, VOTable or annotated PNG](annotate.md), or [interactive HTML](view.md). Review the counts or preview. The HTML file stays closed. If a field report is active, **Include field evidence** uses its measurements and settings for HTML. Clear it to choose another catalogue and detection settings.

Check and Export share the compact-source S/N and area controls. A local catalogue can be a CSV with `ra,dec` in degrees or a saved catalogue accepted by [annotate](annotate.md). Drop it in Check or Export, or enter its path in Check, Compare or Export. A drop in Compare sets the FITS reference. An empty catalogue path skips the local match.

Use **Inspector** for individual pixel and source measurements or **Process** for stacking and restoration. For repeated detections, tracks, light curves and per-object reports, open [Observatory](observatory.md).

## Use an analysis from Field

Open a saved [field report](field.md) with its original FITS and the same slice, or finish a local Field analysis in the window. For example, with the synthetic practice files below, run

```sh
astrocrab field night/01.fits --offline --catalogue catalogue.csv --report field.json
astrocrab view night/01.fits --window --offline --field-report field.json
```

Open Tools with **A**. Check and Export start at the report's minimum S/N and area. Export also takes its matching radius and assumed WCS uncertainty. If a computed radius exceeds the manual range, clear **Match radius** to use automatic matching. Changes in Tools leave the attached report intact.

- **Interactive HTML** with **Include field evidence** checks the saved report against the FITS and uses the report's own settings. The page carries the individual catalogue records, coverage and associations, including multiple matches per detection. The number of catalogue marks counts records drawn separately from the detections.
- **CSV, DS9, Siril, VOTable, PNG** and HTML with the box cleared use the local catalogue in the report and measure the image again. These formats follow the standard annotation or viewer matching rules. Groups and ambiguous associations may differ from Field. The detection count in Tools includes measured members of ambiguous groups. In a full CSV count rows whose `position_basis` is `measured` to include them. Keep the report JSON or the HTML with evidence when you need every association and service response.
- **Check** uses the eligible stars in the report as references. **Compare** looks for nearby catalogue entries around measured residuals. A match against the same stars used for a solution is a consistency check. Use independent stars to test accuracy.

After a local solve, Tools targets the new `solved.fits`. In Field, choose **Original** to return to the input. Switching to another frame or cube plane releases the field evidence and restores the previous detection controls. If the attached report changes on disk, reopen it with the matching image before using it again.

## Run, cancel and save

Check, Diffuse and Compare show their results in the window. Select **Save JSON** before running to keep the full report. Cutout and Export always save a file. **Cancel** or **Esc** stops the current job. Closing Tools or switching frames also cancels it. When a repeat fails or is cancelled, the panel identifies any retained previous result. Save reports before switching tasks. Ctrl+S saves a viewer session separately.

Outputs appear in the directory where you started Astrocrab. For example, `01-h0-p1.compare.json` records a comparison on HDU 0, plane 1. **Copy path** copies its absolute path. Existing names are skipped by adding a number. The window publishes the completed file with a hard link. On a share or removable drive without hard links, start the viewer from a writable local folder and open the inputs by path. A copied CLI command proposes an unused name at copy time. Check that destination again before running it manually.

**Inputs and checksums** shows SHA-256 for the image and any supplied catalogue, field report or reference. Astrocrab checks the files before and after the command, and monitors file metadata while showing the result. Reopen changed inputs. Check file names, catalogue records and coordinates before sharing outputs.

## Limits

- In [region mode](large-images.md#load-one-plane-for-analysis), a sky cutout reads only the region needed for the picture. Checksum verification still reads the file sequentially. To use the other tools, check the memory estimate and choose **Load full plane** on a measurement plane up to 64 Mpx. Wait for local detection, then select **Run**. Switching files or planes restores the original reading mode.
- Use science data. Display-only derivatives are blocked. A sky cutout, subtraction or annotated export requires celestial WCS. Check and Diffuse also work on pixel grids. Without WCS, choose HTML and leave the catalogue empty to export a pixel field.
- Compare accepts reference planes below 32 million pixels in a separate file. Decompress external gzip references larger than 128 MiB after expansion. Local catalogue files are limited to 400 MiB. A child report over 64 MiB requires a smaller field or a higher detection threshold.

## Practice and verification

Unpack [night.zip](../examples/night.zip) and start the first command above in `practice/`. The exposures and catalogue are synthetic. On the first exposure, Check finds 14 astrometric pairs. Compare with `night/04.fits`. Expect a degraded result with two positive and two negative residuals. Click a residual, open Cutout and save a finder chart.

For a reproducible UI check, use a private 24-bit X11 screen at least 1600 × 1000 with scale one, no window manager and networking disabled. Install xdotool, xwd, xclip, Pillow, NumPy and Astropy. Give the script a new scratch directory.

```sh
python3 scripts/check-view-actions.py target/debug/astrocrab check-view-actions
```

The interaction check also builds a real field report on HDU 1, plane 2 of a synthetic cube. A higher S/N threshold leaves 15 detections and 14 matches. It compares exports against the report and the standalone annotation command, changes planes, tests a substituted report and solves a pixel-only FITS against a local reference before returning to the original.
