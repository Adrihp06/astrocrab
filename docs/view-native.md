# The native FITS viewer

Inspect the original grid, measure a pixel or follow an object in a [night of exposures](observatory.md). On [large planes](large-images.md) the viewer requests regions as needed. [Standalone HTML](view.md) is available in both desktop and server builds.

## Compare epochs and bands

Press **Compare** in the image toolbar. Drop a second FITS with sky coordinates onto the window, or select a survey and filter in the **B** menu to request a cutout. An online request sends the field centre and angular size. Opening the menu is local. Use `--offline` to disable survey requests. **Field** can [solve](solve.md) an image that lacks sky coordinates.

```sh
astrocrab view first.fits --overlay second.fits --overlay third.fits --offline
```

Drag the vertical divider in **Split**, or choose **Blend** to vary the opacity of B. Click the percentage to return to the midpoint. The **B** menu changes the comparison without moving the field. The active comparison is loaded in the background. The viewer discards late results after a change of layer or primary frame. Blue gaps indicate missing coverage. The controls and marks continue to measure the primary image A. Press **Compare** again to see A alone.

For desktop planes of 32 to 64 million pixels, use `--full` with enough memory to compare the entire image. Region reads do not support comparison.

[Comparison geometry, survey bands and HTML export](view.md#compare-surveys-and-epochs) describe the limits. This visual overlay uses the supplied WCS. It makes no claim of variability. For a common PSF and a quantitative difference image use [compare](compare.md).

### Check a candidate and resume later

Open **Discover** and select a candidate. Choose **Check other exposures** or open **Compare** and add local FITS files. To request three public cutouts together, choose a band under **B → All three surveys**. The g, r, i and z buttons request Legacy Surveys, Pan-STARRS and DECaPS. Use `--offline` to disable these requests. After loading, **Other exposures** shows the individual detections, gaps and warnings at each position. The search uses two pixels of each reference image. A missing detection alone cannot establish a change.

Wait for the layers to finish. Remove any failed layer with **Remove active layer**. Press **Ctrl+S** to save. Drop the resulting `.session.json` on a window showing the original primary image to reopen the comparison in another window. You can also start it from the terminal.

```sh
astrocrab view first.fits --session first.session.json --offline --window
```

Keep the local FITS files and the field report beside the primary file. The viewer verifies each file by its SHA-256. If they moved, pass the local layers with `--overlay` in their original order and the report with `--field-report`. Cutouts from public surveys are embedded in the session and reused offline. The size limit is 64 MiB. Check the sky positions and cutouts before sharing a session.

## From an exposure to catalogue records

Press **G** for **Field**. [Solve the plate](solve.md) with an overlapping reference exposure, catalogue or local sky index. Use **Query whole field** for a network search, or supply local CSV and JSON files to [match the entire image](field.md) offline. Use the **Objects**, **Coverage** and **Astrometry** tabs to inspect records, gaps, held-out errors and the area supported by reference stars. Select a detection for cross-catalogue evidence. **Q** requests a fresh identification of a point. Use **A** to [run image tools](view-actions.md) on the active image. Whole-plane analysis requires a full image in memory.

```sh
astrocrab view target.fits --analyse --catalogue stars.csv --offline
astrocrab view target.fits --reference reference.fits --offline
astrocrab view target.fits --reference left.fits --reference right.fits --catalogue atlas.csv --offline
astrocrab view target.fits --analyse --online
astrocrab view solved.fits --field-report field.json --offline
```

Choose **+ FITS** for additional [overlapping references](solve.md#combine-reference-exposures). Up to eight exposures can contribute. Select any of them to blink or compare after solving. A [catalogue check](field.md#check-the-plate-against-catalogues) in **Astrometry** reports disagreements separately from the residuals of the fit. Check the original references, band and epoch before relying on a positional association.

**Automatic** treats a plausible WCS as a starting point. It checks available references, fits a new solution when needed, and displays a warning if verification is inconclusive. A strong disagreement blocks an unverified fallback. The original remains available through **Original**. Drop a reference or list onto the open Field panel to change the inputs. Read **Coverage** before drawing conclusions. A successful response may still be shallow or cover only part of the detector.

### Discover

Select a candidate and choose **Check other exposures**. The list keeps its original order. Each badge summarises the loaded references. In **Other exposures**, read the signed flux, aperture S/N, local 5σ limit and reason for each grade. Hover over the limit for the radius and number of controls. Check the [rules and worked example](view.md#local-depth-and-evidence) before interpreting **Mixed** or **Check change**.

Use **Ctrl+E** to save the selected measurements, calibration, flags, alignment checks and reasons in JSON. **Ctrl+S** saves a session for reopening the comparison. Wait for the layers to finish before exporting a complete record.

Choose **Discover** to run field analysis with the configured inputs or to inspect the current results. Select a row to centre and enlarge the source. **Previous** and **Next** move through the list in decreasing S/N order. Inspect held detections under **Objects**, then check **Astrometry** and **Coverage**. An unsupported solution or incomplete search blocks the list. [Review cuts and examples](field.md#discover) explain the checks.

### Reopen results

After **Q** finishes, expand **Details** on a row for catalogue values and positional errors. **Save answer** writes the complete identification to `NAME.answer.json`. Use **HTML** or **Markdown** for a readable report with coverage and disagreements. The files are created in the working directory. Repeated saves add a suffix. Reports can include paths to local data.

**Field** → **Open saved** accepts one `field.json` and one `identify` answer, together or separately. If currently showing results, click **Setup** first. Select a slot before dropping a file, or type the path. **Open locally** rechecks the active FITS, HDU and plane. A successful load replaces the overlays and focuses the saved point. A refusal keeps the current measurements. Open `solved.fits` first when the query used the new plate. Astrocrab never opens an image named inside a report automatically.

## How to ask for the window or the page

| You want | Command |
|---|---|
| The window (desktop build with a screen) | `astrocrab view photo.fits` or `astrocrab view photo.fits --window` |
| An HTML page to keep or share | `astrocrab view photo.fits --html`, or `-o page.html`, or `--no-open` |
| Nothing asked, whatever is pressed | add `--offline` |

* `--window` opens the window or fails with the reason. It never writes an HTML page instead, and a declared `CI` does not stop it.
* By default a desktop build opens a window. In CI or with neither `DISPLAY` nor `WAYLAND_DISPLAY` on Linux it can fall back to HTML for a single smaller plane. Larger images need a display or an explicit full export with enough memory.
* `--html`, `--output` and `--no-open` never need a graphical library, in any build, and never start a window.
* A build without the `desktop` feature has no window: `--window` fails and says how to build one; without options it behaves as before.

The command in the clipboard and the JSON
selection preserves an explicit `--offline` or `--threads N`. Both use
the same command prefix as the standalone page. Without a usable sky
position the JSON command is null. When running a copied command from
0.6.3, add `--offline` yourself for a local measurement.

## Build

The window is the optional Cargo feature `desktop`, off by default, so the CPU and server build has no graphical dependency:

```sh
cargo build --release                      # CLI for servers: no window, no graphical library
cargo build --release --features desktop   # CLI with the window
```

Base: egui/eframe 0.38 (MIT or Apache-2.0) with the glow OpenGL backend only, X11 and Wayland on Linux, no second engine and no
browser, webview or HTTP server. On Linux the window loads libX11/xkbcommon/OpenGL (or EGL) at run time, so the static musl binary
cannot show windows: use a GNU build. Without a GPU, Mesa's llvmpipe gives software rendering.

## Scope of V1 and acceptance criteria

Scope: open a FITS (the reader of the CLI: `.fits`, `.fits.fz`, `.fits.gz`), see it, zoom and pan, pick a source or any pixel, read the
local measurements, ask the catalogue services **only on an explicit action**, compare the answers per service, and take the evidence.

Acceptance, on the test image `sky.fits` with the real engine:

1. 72 detections with the default settings; d6 at X 50.263, Y 34.660 within 0.1 pixel; FITS origin (1,1) and the Y axis up kept through
   zoom, pan and screen scale.
2. The saved d6 answer shows both NED galaxies (0.15 and 1.42 arcsec) as separate rows, Legacy and DELVE apart, and SIMBAD with no answer.
3. A click on the background, on several sources, near an edge and on an image without WCS are all handled and say what they are.
4. Zero requests on opening and while moving the pointer. `--offline` wins over everything.
5. The query runs in the background, can be cancelled, and a late or failed answer never lands on a newer selection.
6. The result is the one of the CLI (`astrocrab identify`): the window runs it and joins it with the same code as the HTML page.
7. The FITS file has the same SHA-256 before and after. The HTML export stays, headless.
8. Opening time, query latency and memory are measured and reported (see the report below).

Not in V1: projects and frames (V2), references, difference and movement (V3).

## Using the window

* **Open**: the image fills the stage with no marks. Detections, catalogue objects and labels are off until you turn them on
  (Marks menu, `D`, `C`, `L`). A click selects a source even if its marks are hidden; the selected one is always drawn, in orange.
* Use the wheel or trackpad to zoom around the pointer and drag to pan. Press `0` or `F` to fit,
  `1` for one input pixel per physical display pixel, or `+` and `-` to zoom in steps.
  **Display** offers Auto, ZScale, min/max, linear, log, asinh and inversion. Changing the display keeps
  the original values and positions. FITS coordinates start at (1,1) and Y goes up at any zoom.
* **Select**: a click on a source shows its measured centre and the distance of the click to it. If several sources are within
  9 screen pixels, none is chosen for you: a list asks. A click on the background selects that exact position and says there is no
  source. Without a sky position (no usable WCS) the window still works in pixels, and the Query button says why it is off.
* **Panel**: RA and Dec, X and Y (centroid for a source, clicked position otherwise), pixel and value; tabs Catalogues and
  Measurements (signal to noise, flux and its error, FWHM, ellipticity, centre error, flags).
* **Query**: `Query services (Q)` asks the public catalogue services about the selection, once, in the background, by running the
  CLI's own `astrocrab identify FILE --pixel X Y --json` and joining the report to the field with the code of the HTML page. "What will be
  sent" lists what goes out: the position, a search radius and the exposure date if the header has one; never pixels, the file name or the
  header. `Esc` cancels (the program is killed at once and nothing of it is kept). The answer is kept for that position only: select
  something else and it is neither shown there nor lost, and an answer about another pixel than the one asked is refused. `--offline` switches
  the button off and wins over everything.
* **Answers**: one row per object and service (service, object, class, separation in arcsec and in sigma, whether it is compatible), with a
  copy of the record link or, if the service has no record page, of a search by position, labelled as such. Services that did not answer are
  named; a missing object then says nothing. Saved `--identify` reports are shown as saved, with the date they were answered.
* **Take it with you**: Copy command (an `astrocrab identify` that repeats the query; run it in the folder of the original FITS, the
  name is relative), Copy coordinates (degrees, sexagesimal and pixel, `Ctrl+C`), Save selection (`Ctrl+E`: `NAME.selection.json` in the
  current folder, never over an existing file). Dropping a FITS on the window opens it in a new window.

Keys: `0` `F` fit · `1` 1:1 · `+` `-` zoom · `Left` `Right` previous or next source · `D` `C` `L` marks · `I` invert · `Q` query ·
`Esc` cancel the query or clear · `/` find by name · `Ctrl+C` coordinates · `Ctrl+E` save selection · `?` the key list.
Keys are not taken while a text box has the focus.

## Region reads

At 32 million pixels per plane, the default desktop path changes to [region reads](large-images.md). Use `--tiles` to try the same path on a smaller file. This mode supports the inspector during the preview. Choose **Load full plane** in Field or Tools to analyse the visible plane, up to 64 million pixels. The controls show an estimate of memory use before loading. For larger planes, `--full` at startup requires enough memory for the whole measurement. A new plate fit has its own 64 million pixel limit.

## Opening a field with full analysis

The window and FITS reader start together. The reader decodes the chosen image once.
It can show a preview before detection finishes for fields with at least 2,000,000 pixels
and for field searches with `--online`. A fast analysis skips the preview. The image
has the FITS orientation, uses the same automatic contrast curve and samples one
pixel near the centre of each block. A short last block is still represented. The
longest side has at most 512 samples. A small or faint source may be absent from
this display. The space for the inspector and toolbars is reserved from the first
frame, so that the field keeps the same position while measurements arrive.

The preview accepts no clicks, measurements or catalogue queries. Esc closes it.
The interactive view replaces it after detection, catalogue matching and sky grid
validation. It uses the original measurements. A read failure closes the window,
returns an error to the terminal and leaves the FITS and any HTML files alone.
With `--verbose`, the terminal reports preparation of the preview texture when
shown. The ready time includes preparation of the final texture. Neither time
measures the moment the desktop compositor finishes drawing.

The detector reads the selected plane into memory once. Zooming and panning request only
the visible 512 × 512 texture regions from those resident pixels. Overlapping margins let
the display interpolate across boundaries. At reduced zoom, powers of two combine samples
to fit the screen. At 1:1, one FITS pixel occupies one physical display pixel, including
on a high-density screen. Only an explicit `--bin N` discards display detail at full zoom.
Detection, aperture measurements and the ruler keep the original pixel grid.

### Set the contrast

```sh
astrocrab view stars.fits --stretch zscale --contrast 0.25
astrocrab view planet.fits --center 512,490 --zoom 3
astrocrab view planet.fits --limits 100,4000
```

Use **Display** for the histogram, black and white levels, and stretch. **Auto** retains
the field stretch on star fields and protects large bright surfaces from clipping when
it recognizes one. **ZScale** uses a linear fit to the central trend of ranked pixel
values. The method is inspired by [IRAF](https://iraf.readthedocs.io/en/latest/tasks/images/tv/display.html).
The sample pattern and rejection rules can differ from DS9. A sparse bright planet
may fall outside that fit. Use the same explicit levels and linear scale in both programs
for a direct comparison. **Reset display** returns to Auto.

### Process

**Process** previews an [unsharp mask or Richardson–Lucy filter](restore.md) around the
centre of the view. The highlighted patch changes the rendering. Cursor values and measurements
remain those of the input. **Save full frame** creates a separate file with pre-filter values
in HDU 1. When a folder is open the same panel can [align and stack exposures](stack.md).
Only the selected files are included. The current frame sets the grid. A click selects
a target for translation when **Use clicked target** is checked.

**Open result** opens an offline window. The HDU selector holds the same centre,
magnification and picked pixel when switching between a filtered image and its
unfiltered partner, or between a stack and its exposure count. This works even
without a sky solution. Detection and live queries are disabled on a filtered plane
or a count map. Check HDU 0 of a stack or HDU 1 of a filter for measurements.

The Linux [window checks](../scripts/reader-ab/README.md) cover early dismissal,
the original FITS checksum, quick key combinations, cancellation, delayed replies
and closing the application while a query is active. The query stand-in invokes
`identify --offline`. The timing run uses an isolated X11 display with software
rendering. The [desktop measurements](reader-latency.md#desktop-window) separate
the first visible field, the interactive view and the process memory peak.

`--threads` sets the budget for reading and measuring, including the `identify`
process started with Query. The GUI has its own thread. `--offline` disables
catalogue requests. Closing the window cancels any current point query.

## How it was checked

Linux, Xvfb with Mesa llvmpipe (software OpenGL, no GPU), user-space packages unpacked into a private cache, a mount overlay in a user
namespace for the server's `xkbcomp`, and `xdotool` for the pointer and the keyboard; nothing installed in the system. Scripts and screenshots
stay with the task and not in the repository.

| Check | Result |
|---|---|
| `sky.fits`, default settings | 72 detections |
| d6 | X 50.263, Y 34.660 in the panel and in the saved selection, RA 150.1056981, Dec +2.1931705 |
| Selection by name, by a click on the centre and by a click on the background | d6, d6, and a position with no source |
| Zoom with the wheel, pan with the mouse, window resized | the same coordinates under the pointer (unit tests also pin the FITS position under the pointer while zooming) |
| Opening, moving, zooming, clicking, `Esc`, with `HTTPS_PROXY` pointing at a counter | 0 connections |
| Saved d6 report | NED rows at 0.15 and 1.42 arcsec apart, Legacy and DELVE apart, SIMBAD named as without answer |
| Query that answers 8 s late, selection moved to a background pixel meanwhile | the pixel shows nothing from it; back on d6, the answer is there |
| Cancel with `Esc` | the program is gone at once |
| Failed query / `--offline` | the failure is shown and `Query` can be pressed again / the button is off, no program started |
| Real services, asked by pressing Q for d6 of `sky.fits` | the same rows as the saved report (NED at 0.15 and 1.42 arcsec, Legacy, DELVE), 36.9 s because SIMBAD did not answer (its three mirrors time out) |
| FITS file before and after | same SHA-256 |

Tests of the window run without a screen (`cargo test --features desktop view`): the geometry, the origin (1,1), the sexagesimal form and
the logo decoding. `cargo clippy --all-targets -- -D warnings` is clean without and with the feature, and the default tests pass.

## Historical measurements before full-resolution tiling

Software rendering (llvmpipe) on a server with the process on CPUs 0 to 5, three runs each, window up and drawn:

| Image | Analysis before the window | Peak memory (VmHWM) |
|---|---|---|
| `sky.fits`, 256 x 256 px, with WCS | 0.01 s | 136 MB |
| 4096 x 4096 px, 16 bits, no WCS, shown in blocks of 2 | 0.29 to 0.35 s | 238 MB |

The window was on screen 0.1 s after the start for `sky.fits` and 0.3 to 0.45 s for the 4096 x 4096 image. These are one server, one image
type and no laptop: they say nothing about 8192 x 8192, compressed files or a GPU. The query took 36.9 s with the real services; that is
network time, not the window's. Pointer and zoom latency were not measured.

## Series viewer

The follow-up [series viewer](series.md) adds HDU and plane selection, folders, a source list, WCS blink, a histogram,
measurements and exports. The V1 figures above describe the initial build. For the newer build see the timing tables in
that guide. The window still copies links without opening a browser. The test hook `ASTROCRAB_VIEW_QUERY_PROGRAM` lets the
interaction tests use a local response in place of a query.

## Requirements on Linux

The window loads libX11 or Wayland, xkbcommon and OpenGL or EGL at run time. A GNU build is needed (the static musl one cannot load
them). Without a GPU, Mesa llvmpipe gives software rendering. If the graphics driver cannot open a window, use `--no-open -o review.html`.
