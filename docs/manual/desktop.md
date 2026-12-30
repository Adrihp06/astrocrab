Open a FITS image in a native window to inspect a point of light and see which catalogues list an object nearby.
Astrocrab measures sources locally. Each catalogue supplies its own names and classifications.

Press **G** for [Field](field-guide.html) to solve sky coordinates, query the whole image and inspect each source. Press **A** for [Tools](view-actions.html) to run checks, compare a reference exposure, measure diffuse light, make a cutout or export results. Both panels require the desktop build in this checkout.

For more than one exposure, try the [five-frame lesson](night.html). Open [Observatory](observatory.html) to review uncatalogued candidates, light curves and tracks in the same window. The [series controls](series.html) cover the image list, HDUs, cube planes, blink, contrast, the ruler, aperture measurements, exports and reopening a saved session. To inspect extended light, load a [diffuse footprint](deep.html#try-the-example).

## Start

```sh
astrocrab view sky.fits
```

Download [sky.fits](../sky.fits) and run the command in the folder where you saved it. The field opens with 72 detections and no marks covering the image.

1. Press `/`, type `d6` and click the matching row. You can also click near FITS pixel `50, 35`. The measured centre is `50.263, 34.660`.
2. Press `Q` or click **Query services**. The panel lists the objects near that position, their separations and which services replied. Press Esc to cancel.
3. Press `Ctrl+E` to save the selection in `sky.selection.json` in your current folder. A second save uses `sky.selection-1.json` if the first file already exists.

To try the first and last steps without any network access, start with `astrocrab view sky.fits --offline`. To verify and query a field at startup, use `--analyse --online`. The shorter `--online` by itself requests the original annotation overlay. In the inspector, use **More catalogues** → **Search VizieR and VO** for a wider point search.

For [large images](large-images.html) of at least 32 million pixels per plane, the window reads visible regions as you move. Click a pixel to read its original value. The sampled **Preview** can miss faint stars. Wait for **Region reads** before judging a region. For planes up to 64 million pixels, select **Load full plane** to run the field analysis without reopening the file. Check the memory estimate first. For larger images `--full` requests full loading at startup. Plate fitting is limited to 64 million pixels.

On smaller images the preview can appear while Astrocrab measures sources. Wait for the controls before inspecting a point. Press Esc to close this preview. `--threads 1` limits reading and measurement to one thread, including the local `identify` command behind Query. Use **1:1** for original detail.

## Compare epochs and bands

Press **Compare** and drop a second FITS on the image. Alternatively, open **B** and select a survey and band. Only a survey request sends the field centre and angular size. To work offline, supply your own images with sky coordinates.

```sh
astrocrab view first.fits --overlay second.fits --overlay third.fits --offline
```

Drag the orange divider across the field in **Split**, or use the slider in **Blend** to vary the opacity of B. Click the percentage to reset it to 50%. Choose another B without changing the zoom. Press **Compare** again to show A alone.

Blue gaps mark missing data in B. The cursor measures A. Look under **Other exposures** for measurements on B. Check both WCS solutions before interpreting an offset. Each layer has its own brightness scale. For a quantitative difference image use [compare](compare.html).

[Survey bands and offline HTML](view.html#compare-surveys-and-epochs) describes coverage and size limits. Use `--full` for desktop planes of 32 to 64 million pixels if memory permits.

### Check a candidate and resume later

For a quick test use the [two-night exercise](view.html#reproduce-a-two-night-example). Select d23 and inspect the two rows. A peak in the first reference and a quiet, sufficiently deep aperture in the second give **Mixed**. Use **Ctrl+E** for a JSON record of the selected measurements and reasons.

Open **Discover** and select a candidate. Choose **Check other exposures** or open **Compare** and add local FITS files. To request three public cutouts together, choose a band under **B → All three surveys**. The g, r, i and z buttons request Legacy Surveys, Pan-STARRS and DECaPS. Use `--offline` to disable these requests. After loading, **Other exposures** shows the individual detections, gaps and warnings at each position. The search uses two pixels of each reference image. A missing detection alone cannot establish a change.

Wait for the layers to finish. Remove any failed layer with **Remove active layer**. Press **Ctrl+S** to save. Drop the resulting `.session.json` on a window showing the original primary image to reopen the comparison in another window. You can also start it from the terminal.

```sh
astrocrab view first.fits --session first.session.json --offline --window
```

Keep the local FITS files and the field report beside the primary file. The viewer verifies each file by its SHA-256. If they moved, pass the local layers with `--overlay` in their original order and the report with `--field-report`. Cutouts from public surveys are embedded in the session and reused offline. The size limit is 64 MiB. Check the sky positions and cutouts before sharing a session.

## Reopen results

After **Q** finishes, expand **Details** on a row for catalogue measurements and positional errors. **Save answer** keeps the complete JSON document. Choose **HTML** or **Markdown** to read the report. It may include local paths. The usual `Ctrl+E` shortcut saves a selection, which is a different file.

Open the FITS used for the query. When the run made a new plate, this file is `solved.fits`. In **Field**, click **Setup** if you are viewing results, then **Open saved**. Choose the field or point slot and drop the corresponding JSON file. You can fill both. **Open locally** checks the image, its plane, the detections and catalogue matches. It selects a point answer in the inspector. Press **G** to return to the field. See the [guided example](field-guide.html#keep-a-point-answer).

**Copy command** and the command in the saved selection
keep any `--offline` and `--threads N` options you supplied.
See the [desktop measurements](reader-latency.html#desktop-window).

![The native window of Astrocrab showing sky.fits with source d6 selected: the image on the left and, on the right, the Query services button and the rows of a saved answer from DELVE, NED and Legacy.](../desktop-view.png)

The screenshot shows d6 after selection. The DELVE, NED and Legacy rows come from a **saved answer** from 26 December 2026 at 15:21 UTC.
A fresh query may give different results. To reopen your own catalogue answers, use the [guide](guide.html) to create `d6.json` with
`identify --report`. Run `astrocrab view sky.fits --identify d6.json` and select d6. The `Ctrl+E` file records the viewer selection and has a different format.

[Legacy Surveys / D. Lang (Perimeter Institute)](https://www.legacysurvey.org/acknowledgment/) provided the image under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
`sky.fits` is a 256 × 256 pixel cutout from DR10 in the r band. Astrocrab adds the grey stretch, orange ring and label.

## Recover visible detail

1. Press **1** to see the original pixel grid. The initial preview is temporary. The full view loads visible regions as you zoom.
2. Open **Display**. Try **Auto** for a planet or **ZScale** for a star field. A manual black or white limit gives a fixed scale. To repeat a DS9 view, use its linear cuts in the same units.
3. For several comparable exposures, open the folder and use [Process → Stack](stack.html). Check the counts in HDU 1.
4. For one image or a stack, use [Process → Detail](restore.html). Toggle the preview and inspect empty sky too. The filtered output carries its unfiltered samples in HDU 1.

```sh
astrocrab view sky.fits --center 50.263,34.660 --zoom 5 --stretch zscale --offline
```

## Which download has the window

| Download | Window |
|---|---|
| Linux x86_64 and ARM64, `unknown-linux-gnu` (built on Ubuntu 22.04, glibc 2.35) | yes |
| macOS Intel and Apple silicon | yes |
| Windows x86_64 | yes |
| Linux x86_64 and ARM64, `unknown-linux-musl` | no: command line and HTML page only |

`cargo install --git https://github.com/Adrihp06/astrocrab --tag v0.7.12 --locked --features desktop astrocrab` builds the public desktop
version. The same command without `--features desktop` builds the version for servers. See [Install & update](install.html).
Check what you have with `astrocrab view --help`.

## Window or page

| You want | Command |
|---|---|
| The window (desktop build with a screen) | `astrocrab view sky.fits` or `astrocrab view sky.fits --window` |
| An HTML page to keep or share | `astrocrab view sky.fits --html`, or `-o review.html`, or `--no-open` |
| Nothing asked, whatever is pressed | add `--offline` |

`--window` requests a native window explicitly and reports an error if it cannot open one. Server builds write HTML by default. When a desktop build runs in CI or on Linux without a display, it can also fall back to HTML on smaller planes. Explicit HTML output requests a full analysis even on large planes. Check available memory before running it.

Use `--no-open` to save a self-contained HTML page. Both viewers accept local catalogues and reports.

```sh
astrocrab view sky.fits --no-open -o review.html           # write a page, open nothing
astrocrab view sky.fits --catalogue field.json             # use a catalogue you saved before
astrocrab view sky.fits --identify d6.json                 # join a saved identify report
astrocrab view sky.fits --online --no-open -o review.html  # ask the services once, keep the page
```

Try the [interactive example](view-example.html) with the saved measurements and catalogue entries for `sky.fits`.

## What is precalculated and what you ask

| Where | What | Needs a network |
|---|---|---|
| Web example on this site | The detections, saved catalogue and one saved report of `sky.fits`, shown by a page that makes no request | No |
| Your installed program | Detections of your image, always | No |
| Your installed program | A catalogue you saved (`--catalogue`) or a saved identify report (`--identify`) | No |
| Your installed program | **Query services**, `--online` or a live `identify` lookup | Yes, search parameters only |

**Query services** runs `astrocrab identify` on the selected position in the background. Selecting a different source keeps its results separate.

## Keyboard and mouse

Use the wheel to zoom around the pointer, drag to pan and click to select. These shortcuts apply to the native window.
The [browser page](view.html) has its own controls.

| Key | Does |
|---|---|
| `+` `-` | Zoom in or out |
| `0` or `F` | Fit the image to the window |
| `1` | Show the image at 1:1 |
| Left and right arrows | Previous or next source in order of increasing X |
| `I` `D` `C` `L` | Invert, detections, catalogue, labels |
| `/` | Find a source by name |
| `Q` | Query catalogues for the selection |
| `Ctrl+C` | Copy coordinates |
| `Ctrl+E` | Save the selection as JSON |
| `Ctrl+S` | Save the session for `--session` |
| Page Down / Page Up | Next or previous exposure in a folder |
| `B` | Blink with the previous image |
| `R` | Measure a separation |
| `?` | Show keyboard and mouse controls |
| Esc | Cancel a query or clear the selection |

On macOS use Command in place of Ctrl. **Copy command** uses the FITS file name. Run the command from the folder that contains the image.

The first pixel is 1,1 as in the FITS standard, and y grows upwards. A click reads the pixel under it, and when several sources are
near it the viewer lists them and does not pick one.

## Reading a source card

The card shows what was **measured in your image** (centroid, S/N, width, ellipticity, flux in image units) apart from what each
**catalogue lists** (object, class, separation, link), with who said it. A catalogue magnitude is never mixed with your measurement. A
nearby entry is a coincidence of positions and not an identification. If a service did not answer, the card says so and says that a
missing object then means nothing.

## Data and privacy

- The image is only read. It is never written, and a page is never written over a FITS file or over a file that is not a page of this command.
- The window can copy a catalogue link for you to open in your browser.
- **Query services**, `--online` and a live `identify` command send the **search parameters** (position, radius, and date, observatory or name where used) to public services (SIMBAD, NED, VizieR, Legacy Surveys and others,
  listed in [Network & privacy](operations.html#network-and-privacy)). The pixels, the header and the file name stay with you.
- The HTML page works offline. It includes a picture of your field, positions and any embedded catalogue results. Review the file before sharing it.

## Difference between a CLI result and a catalogue entry

`identify` says what it **measured** at a pixel and what services **listed** near it. A catalogue entry is a record somebody else
made, with its own position error, epoch and completeness. The viewer shows both in separate blocks. Two different objects at a
distance of 1.4 arcseconds are two rows, not a join. See [identify](identify.html) and [the verdicts](answers.html).

## If it does not open

| Symptom | Cause and action |
|---|---|
| `astrocrab view` writes a page and no window | This build lacks the `desktop` feature. Download the desktop archive or build with `--features desktop`. |
| No window on a server or in CI | There is no display. Use `--no-open -o page.html` and open the file elsewhere. |
| The file is refused | The FITS file cannot be read or has no image. Run `astrocrab doctor FILE` and `astrocrab image FILE`. |
| The sky position is "not computed" | The WCS cannot be interpolated well enough or is missing. The viewer still shows pixels and detections. |
| The window is slow with a very large image | The initial overview samples the field and refines over time. [Start near your target](large-images.html) at 1:1 to avoid reading the entire plane. |
| Linux: the binary does not start | The gnu build needs glibc 2.35 or newer (Ubuntu 22.04 or later). On older systems use the musl download for the HTML page. |
| Linux: "cannot open a window" | The window loads libX11, xkbcommon and OpenGL (or EGL) when it runs. Install them, or without a GPU use Mesa's software renderer. The static musl build cannot show windows. |

Alternatives: the [browser page](view.html), [annotate](annotate.html) for a PNG, or [DS9 and Aladin](interchange.html).

## Command help

See [view help](cli-view.html) for the current desktop and server builds.
