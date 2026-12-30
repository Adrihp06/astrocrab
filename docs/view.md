# view: open an image in your browser and pick a source

`astrocrab view photo.fits --html` writes one local HTML page and opens it in your default browser. The page shows the image, the sources
that `detect` measures in it and, if you give it a saved catalogue, the objects that the catalogue lists there. You can zoom to a
point, pan, invert the brightness, hide the detections or the catalogue objects, choose a source by name or by click, and copy the
`astrocrab identify` command that asks the services about the exact point. It is the light, portable way to look at a field: no
server, no installation, no graphics library in the binary, and it works over a copy of the file on any computer that has a browser.
The native window of the desktop builds is the [desktop viewer](desktop.html) of the manual.

## Compare surveys and epochs

Give the primary image A and one or more comparison images B. The CLI writes the comparison into a single page that works without a connection.

```sh
astrocrab view first.fits --overlay second.fits --overlay infrared.fits --offline --no-open -o epochs.html
astrocrab view solved.fits --field-report field.json --overlay reference.fits --offline --no-open -o field.html
```

**Split** puts A on the left and B on the right. Drag the orange divider to move the boundary without panning. In **Blend**, the slider sets the opacity of B, from 0% for A alone to 100% for B alone. Click the percentage to reset to 50%. Switch B in the menu without losing the current sky position. Keyboard users can focus the slider and use the arrow keys, Home and End. Zoom, pan and invert apply to both images. Stripes identify gaps in B. The cursor, field marks and click queries refer to A, even under B. **Other exposures** reports the separate measurements on B.

To request a public cutout explicitly, use a survey and band. These requests send the position and size of the field. The generated HTML contains the resulting images and credits and makes no further requests. `--offline` rejects survey requests. The following example contacts two services.

```sh
astrocrab view field.fits --survey legacy:g --survey ps1:y --no-open -o bands.html
```

| Survey key | Available bands | Image source |
| --- | --- | --- |
| `legacy` | g r i z | Legacy Surveys DR10 |
| `ps1` | g r i z y | Pan-STARRS DR1 via CDS |
| `decaps` | g r i z | DECaPS DR2 |

The date on a survey layer is the survey's observing range. A stacked cutout can combine many epochs. Local labels use FITS filter and observation metadata when available. Coverage is the fraction of A's pixel centres with finite resampled data in B. Survey cutouts use the native pixel scale with a size cap and can cover just the central region. A failed layer stops HTML generation before any output is replaced.

### Reading a comparison

Use a [verified WCS](field.md#check-the-plate-against-catalogues) on both inputs. For each centre on A the reader computes sky coordinates and projects them back to B. It keeps a sample only if the return trip to A agrees within 0.01 pixel. This is a numerical check. A wrong header can still pass it. The comparison does not register stars or adjust the PSF, exposure or photometric scale. Stretch limits are computed separately. Inspect changes with [compare](compare.md) before interpreting differences in flux, colour or apparent size.

The reader bilinearly interpolates finite neighbours and renormalises their weights. A missing nearest sample stays masked. There is no extrapolation beyond the outer pixel centres. The display can average blocks when binned or zoomed out. Original FITS files are read only. For B, each local file uses its first WCS image HDU and first plane. Use a separate FITS for another plane. Supply up to eight layers. Each plane is limited to 64 million pixels. The HTML has an additional limit of 64 million comparison samples in total after binning. Use `--bin` for the HTML limit or a smaller cutout for large planes. Review source names, image permissions and attribution before sharing the file.

## Check other exposures

Select a measured source or open **Discover** and pick a candidate. **Other exposures** shows the result at that sky position for every loaded B. Choose a row to inspect the layer. The browser does all its work offline. To include a comparison in the page, supply the images or surveys when creating it.

Astrocrab runs its compact-source detector on the original pixels of each B at a threshold of 5 with at least three pixels. It searches within two native B pixels of the projected position. The radius in arcseconds depends on the image scale. The thumbnail shows a 27 × 27 cutout on the grid of A. Up to 2,048 positions per layer get thumbnails, prioritising unmatched detections. All measured positions get checks.

| Result | Interpretation |
| --- | --- |
| Nearby detection | The card gives the signal-to-noise ratio in B and the angular offset. Check the image and WCS before associating the sources. |
| No detection | The detector found no qualifying peak inside the search radius. A shallower image, a different band or motion can explain it. |
| No coverage | The position falls outside B or lacks usable data at its centre. |
| Edge, Incomplete pixels, Saturated | The 5 × 5 neighbourhood fails a quality check. |
| Ambiguous, Shared, Flagged | Inspect the possible counterparts or detector warnings before drawing a conclusion. |
| Uncertain WCS, Not assessed | The transform or measurement could not be used. |

Identical pixel data are marked as a repeat of A. Distinct timestamps can still refer to overlapping observations. A survey mosaic can include many nights. These checks alone cannot prove variability, identity or a discovery.

## Local depth and evidence

Can another exposure detect a source this bright? Open **Discover**, select a detection and read **Other exposures**. The first measurement belongs to A. Each B row pairs a peak search with a forced aperture at the sky position measured on A. The aperture stays there even if B has no peak or its nearest peak is offset. Select the row to inspect that image.

```sh
astrocrab view solved.fits --field-report field.json --offline \
  --overlay Night-1.fits --overlay Night-2.fits --no-open -o review.html
```

Omit `--field-report` to check measured sources without a saved catalogue review. Omit `--no-open -o review.html` to use the desktop window. The measurements use the original grids before display reprojection, binning, stretch and blend. Hover over the limit for the aperture radius, usable control count and zero point source.

### Read the measurements

* **Flux** is the sky-subtracted sum in image units. A negative value is useful information. The aperture S/N uses this signed flux and its uncertainty. A nearby peak has a separate detector S/N.
* **5σ** is a local estimate for that aperture. Multiplying the background uncertainty by five leaves out shot noise from the target. It estimates sensitivity at one position. Use injection and recovery to measure completeness.
* A positive flux at S/N of at least three can have an aperture magnitude. With zero point Z and flux F the magnitude is Z − 2.5 log10(F). Substituting the 5σ flux gives the limiting magnitude. A larger limiting magnitude means a fainter source could be measured. Errors omit uncertainty in calibration, PSF and centring.
* The viewer accepts integrated nanomaggies (AB, 22.5), positive MAGZP or MAGZERO, or FPA.ZP with a positive exposure time. Check the header convention. Contradictory systems or zero points, surface brightness units, count rates and unverified Pan-STARRS HiPS cutouts do not supply a magnitude. A header zero point with an unknown magnitude system can give an instrumental scale only. It cannot support a change comparison.

### Interpret the evidence

| Label | What to check |
| --- | --- |
| Repeat | A unique nearby peak within one B pixel also has aperture S/N of at least five. Inspect the offset and band. Two objects can share a line of sight. |
| Check change | No peak, absolute aperture S/N below three, and enough local depth to expect a signal like A. Inspect the original frames and run [image subtraction](compare.md). |
| Shallow | The limit is brighter than A. A steady source could fall below it. |
| Mixed | A possible change coincides with a repeat or conflicting signal in another layer. Inspect those layers separately. |
| Inconclusive | Read the reason. Missing coverage, inadequate alignment, a warning or incompatible calibration can prevent comparison. |
| Excluded | The exposure cannot give independent timing evidence. Its measurements may still help with colour or morphology. |
| Pending or Incomplete | A window layer is loading or has failed. Wait or remove the failed layer and inspect the others. |

These rules preserve the [Discover list](field.md#discover) and its order. They do not assign an identity, probability or discovery status. A single-frame cosmic ray can still look like a change. Check other exposures and motion. For a moving object the aperture stays at the original position.

### When a comparison is usable

A must pass the source checks and have aperture S/N of at least five. A held field detection, an unreliable shape, contaminated sky or missing empirical controls prevents a positive grade. Astrocrab requires at least eight unique nearby pairs with a median offset at most 0.75 B pixel and a 90th percentile at most 1.5 B pixels. These offsets describe matches inside the two-pixel search. They cannot establish absolute accuracy.

For a missing peak, at least three local pairs must agree within one B pixel inside a radius of one fifth of the shorter side of A. The filter and instrument names must match, and both systems must be AB, Vega or ST on the same scale. The stellar FWHM in each image must be measured from at least three stars and fit within 1.5 aperture radii. The angular FWHM ratio B/A must lie between 0.8 and 1.25. **Check change** requires a limit fainter than the measured magnitude of A by more than 0.5 mag plus three times its statistical error. Near the threshold the result stays inconclusive. The aperture has no PSF correction. Check the seeing, passbands and zero points before interpreting brightness.

Each input needs usable timing and exposure length. Survey cutouts without verified epochs, combined images and unsupported clocks cannot establish a change. The viewer checks A against each B and checks B against earlier layers for duplicates, overlapping intervals, shared exposure identifiers and possible shared noise. These checks can miss cropped or reprocessed copies. Check provenance even when the dates differ. **No coverage** applies to the loaded cutout only.

### How local depth is estimated

The radius is three native pixels on A. B uses the same angular radius at the local pixel scale. A radius outside 1–12 B pixels is unsupported. An 8 × 8 subpixel grid estimates boundary weights. At radius three the sky annulus spans five to nine pixels. A clipped median sets the sky. The model includes the noise of the weighted sum and sampling uncertainty of the sky median.

Astrocrab translates the aperture without resampling to the 24 other positions of a 5 × 5 grid, spaced by ceil(4 × radius) + 1 pixels. Missing, saturated, padded and rejected border pixels invalidate a control. The scatter uses 1.4826 times the median absolute deviation after rejecting outliers beyond 3.5 times the larger of the initial scatter and model error. With at least 12 usable controls and positive scatter, the empirical error includes the sky median uncertainty in quadrature. The larger of model and empirical error sets the limit. The flux error also includes source shot noise when a usable gain is available.

**Model only** warns that the empirical check failed. **Background error only** means the flux error lacks source shot noise. Strong gradients, excessive outliers, a biased control median, nearby contaminants or unreliable peaks can suppress limits and magnitudes. Correlated noise, blending and extended galaxy light can still bias a reading. For surface brightness use [diffuse light measurements](deep.md).

### Reproduce a two-night example

From a checkout with NumPy and Astropy installed, choose a new output directory and run the offline exercise.

```sh
python3 scripts/check-view-photometry.py ./target/release/astrocrab exercise
```

Open `exercise/references/ABRIR.html`, choose **Discover** and select d23. These images and the AB calibration are synthetic. A measures 18.31 mag. Night 1 has a nearby peak. Night 2 has no peak, a signed flux around −34.54 ADU and a local limit of 24.74 mag. Its magnitude stays blank. The summary reads **Mixed**. Compare d149 and then d47, where one reference has a coverage gap.

## Save a browser comparison

Click **Save** and keep the downloaded JSON with the HTML. Reopen that page and choose **Resume** to load the JSON. The page checks its embedded data against the saved digest before changing the view. Keep the original HTML because the bookmark contains only display state and the selection. The desktop window uses a separate session format.

## Review a whole field offline

```sh
astrocrab field image.fits --offline --catalogue first.csv --catalogue second.csv --report field.json
astrocrab view image.fits --field-report field.json --no-open -o field.html
```

Filter measurements by match status, select a detection to compare nearby records, and inspect catalogue coverage. When the report includes an [astrometric solution](solve.md), check the supported area and withheld stars. A projected position beyond the fitted area is marked as extrapolated. The file embeds the catalogue evidence. Check its contents before sharing. A saved page works without the CLI but cannot solve a new image or perform live searches. Use the [native window](view-native.md) for those actions.

For a link straight to a source, append `#d6` to the address of the saved page, for example `field.html#d6`. Use `#coverage` to open the service list and any astrometric checks. Keep the same HTML file. The number belongs to that measurement and may change if you run the detector again.

## Other exports

```sh
astrocrab view photo.fits --html --offline
astrocrab view photo.fits --html --catalogue field.json
astrocrab view photo.fits --html --identify d6.json
astrocrab view photo.fits --online --no-open -o review.html   # ask the field once, keep the page, open nothing
```

The path of the page is always printed on the standard output, and nothing else is. A short summary goes to the standard error.

## Focus and brightness

```sh
astrocrab view field.fits --stretch zscale --no-open -o field.html
astrocrab view planet.fits --limits 100,4000 --center 512,490 --zoom 3 --no-open -o planet.html
```

Press `1` or **1:1** to see a single detector pixel on each physical screen pixel.
`0` fits the whole image. The centre is in one-based FITS coordinates with Y upwards.
`--center X,Y` starts at 1:1 unless you supply a zoom factor.
A high-density screen shows more of the field at the same physical magnification.

The page keeps the stretch used at generation. Use `--stretch zscale` for a star
field. Its default contrast is 0.25. Larger values narrow the interval.
The algorithm samples up to 1,000 values across the plane, sorts finite samples
and fits a line to the ranks with iterative rejection. A degenerate fit falls back
to the finite range. Different programs can select different limits.
For bright objects try Auto first. For repeatable comparisons use `--limits BLACK,WHITE`
in image units. A fixed interval defaults to linear and also works with `--stretch log`
or `--stretch asinh`. `--stretch minmax` uses the full finite range. Open the
[desktop viewer](view-native.md) to change levels interactively.

## What it does and does not do

- **Offline by default.** Making the page asks nothing. The page itself never makes a request: not when it opens, not when you click a
  mark, not for scripts, fonts or images. It carries a content security policy (`default-src 'none'`, `img-src data:`, the script and
  the style by their hashes) that makes the browser refuse any request even if something in the data tried to make one. Links to
  other sites exist only as ordinary links that you click yourself, with `rel="noopener noreferrer"`, and only to a short list of
  hosts.
- **`--catalogue FILE`** shows a catalogue that you saved before: the JSON of `annotate --report` or `region --json`, or a CSV with
  `ra` and `dec` in degrees (see [annotate](annotate.md)). If the file is the report of `annotate` it also says whether it was complete
  when it was made and which services did not answer; the page repeats that wherever it lists what the catalogue says. A CSV does not
  say, and the page says that it is not known.
- **`--online`** asks the catalogue services once for the whole field, exactly as `annotate` does (same services, same limit of 2
  degrees), before the page is made. What did not answer is on the page, with the words "the list is incomplete, and a missing object
  means nothing". Nothing is extrapolated: coverage that is incomplete is never read as a new object.
- **Detection and pairing are those of `detect` and `annotate`.** `view` calls them; it has no mathematics of its own. A detection
  and a catalogue object closer than the matching radius are shown as a position coincidence, not as an identification. Neighbours
  are listed with their separation and the limit of the search (5 arcseconds in this field); being near is never taken as being the
  same object.
- **No classification.** The page does not say what a source is. It shows what was measured, what the catalogues list and who said
  it, and what is absent or unanswered, apart. Nothing in it says that something is new, unknown or a supernova.

## The page

The header has the logo and the file name (the name only, never the folder). A thin bar over the image has zoom, Fit (the whole
field), Invert and a **Marks** menu with three layers: detections, catalogue, labels.

**The field opens clear.** The layers are off, so the marks do not cover the photometry. What you ask for shows: the selected source
(orange ring, a short label), everything within a few pixels of the mouse pointer or of the keyboard cursor (the "lens", whatever the
layers), and the candidates of a tap. With a layer on, its marks are thin and small. A click or tap still finds every source near it,
layers or not, and lists them when there are several: it never picks one for you.

**The side panel starts as a list**: columns ID, Nearby entry (the catalogue object a detection is matched to, or "ambiguous", "catalogue only") and S/N,
brightest first. It is windowed (only the rows in view exist), so a field of 8700 sources has no 8700 nodes. Typing in the box filters
it by name, matched catalogue name or candidate name; Up/Down, Page keys and Enter work in the list and in the box; a row can be
clicked. When `--identify` gives a single saved answer, that source is shown at once and highlighted. **← List** (or Esc) goes back.

A source card has its name, kind, sky position, centroid and clicked pixel, then two tabs. A small **Copy command** button sits by the
title (and **Copy for pixel** when a pixel was clicked); the command text, the pixel variant and Copy RA Dec are under "Command and
coordinates".

- **Catalogues**: one row per catalogue and object, with the separation and the link to the record (when the service has a page
  that is built from its name) or to the sky at the position (clearly marked "Sky at the position", dashed, and never presented as
  the record). The saved report's services are listed with what each one answered.
- **Measurements**: what was measured in the image, apart from every catalogue: centroid and error, S/N, FWHM, ellipticity, angle,
  flux with its error in image units, and an instrumental magnitude only if the header has a zero point. A catalogue magnitude is
  never mixed with it.

A click reads the pixel under it. The first pixel is 1,1 (the FITS convention), `y` grows upwards, and it stays right after zooming
or panning, at the edges of the image and in an image shown in blocks. The pixel and the centroid of a source are told apart: the
panel gives both, and the distance between them. If several sources are near the click, the page lists them and does not choose.
A source can also be chosen by name (type in the search; arrows and Enter choose) or with the keys:

| Key | Does |
|---|---|
| Arrows, Shift | Move the pixel cursor (10 pixels with Shift); Alt pans |
| Enter | Select the pixel under the cursor |
| `+` `-` `0` `1` | Zoom in, zoom out, fit, actual pixels |
| `[` `]` | Previous or next source |
| `I` `D` `C` `L` | Invert, detections, catalogue, labels |
| `/` | Find a source by name |
| `?`, Esc | Keys; back to the list |

On a phone, tap to select, drag to pan, pinch to zoom. Everything also has a visible button.

### The sky position of a pixel

A source has the sky position that its record carries. For a pixel where no source was measured, the page does not run the WCS (that
would be a second copy of the mathematics, in another language). It holds a grid of positions that the image's own WCS computed, and
interpolates. The grid is kept only if, before it is written, the interpolation was checked against the WCS at places between the
nodes and was good to 0.02 pixel; the largest error found is in the page (for `site/sky.fits`, under 0.0001 arcsecond; the browser
test read at most 0.002 arcsecond from `identify`, which is the rounding of the six decimals of a degree that the page prints). If the WCS cannot be interpolated that
well (a strong distortion, a pole) there is no grid, and the page shows "not computed" for a pixel and keeps the positions of the
sources. An image with no usable place in the sky still opens: it shows pixels and detections and says so, with no catalogue and no
command to copy.

### The command to copy

`Copy command` puts `astrocrab identify FILE --pixel X Y` on the clipboard and shows it as text. For a source, X and Y are
its centroid; `Copy for pixel` (shown when a pixel was clicked) gives the pixel that was clicked; both are listed under "Command and coordinates". It runs as copied, from the folder that holds the image (the
page keeps the file name only). The file name is quoted for a shell; if it has characters that cannot be quoted safely (a line
break, a control character) no command is offered.

The HTML page always works offline. A copied command is a separate CLI invocation.
Both copy buttons preserve any explicit `--offline`
and `--threads N` options passed to `view`. Without `--offline`, running
`identify` can contact public catalogues.

## Joining a saved point report: `--identify FILE.json`

`identify --report FILE.json` saves what the services said about one point. `view` can show it in the field, on the source it was
made for. A report is joined only after these checks, and is refused, with the reason on the page and in the notes, otherwise:

1. The input must be an `identify` report for the same SHA-256, FITS part and plane. The requested pixel must fall inside the image.
2. For a single source, the viewer repeats the measurement on the same local window of at most 513 × 513 pixels. The local identifier and centre must agree to 0.01 pixel and its sky position to 0.05 arcsec. The query and the answer must refer to the same position.
3. Window and field detections can have different numbers. A verified source is attached only to a unique full-frame detection within 0.1 pixel and 0.05 arcsec. Otherwise its answer is kept on a separate pin.
4. A pixel query without a single source becomes a pin. Its sky position must agree with the image to 0.05 arcsec plus the interpolation error of the grid.
5. For extended searches the viewer checks the service counts, sky positions, offsets and positional compatibility of the saved table candidates. This checks internal agreement. The catalogue claims themselves require independent verification.

What is taken from it is each record that each service listed (with its separation, class, kind and link) and the coverage of each
service: matched, no match, no answer, not covered, no match with coverage unknown. A service that did not answer stays "did not
answer"; it never becomes "no match". What is not taken: its host, its verdict, its groups of aliases and its own measurement of the
source. They answer one question and would claim more in the field than the field supports. The measurement shown is always the one
made in this view. Two reports of the same source are shown as two blocks, each with its own date, not merged. Two entries of
the same service stay two rows (NED lists COSMOS 1622959 and COSMOS 1622958 near d6 of `site/sky.fits`; they are two rows).

## What the file keeps from your machine

The page contains an overview and, for larger fields, embedded PNG tiles. It includes float32 pixel values for unbinned images up to one million pixels,
the marks, notes and joined reports. Comparison pages also contain layer names, observation metadata, display images and source checks. Keep the separate JSON bookmark to resume a review. Every name and text from a
catalogue or a report is put into the page as text, never as markup or code: there is one `<script>` that is this program's, and
the data is JSON in a block that cannot be closed from inside.

Writing is safe for the inputs. The image is only read. The page is never written over the image (by its name, a link, or a hard
link), over any file that is a FITS image or named like one, over the `--catalogue` or `--identify` files, or over a file that is not
a page of this command. It is written beside its destination and renamed, so a failure leaves the old page.

## Size, speed and limits

A field over four million display pixels or wider or taller than 4096 pixels
gets a small overview and multiple zoom levels. All levels are embedded in
the page. The browser decodes the visible 512 × 512 regions as needed. At full
zoom each input sample has a separate eight-bit display value. FITS colours,
the precision of the original floating-point array and the raw file are not
recoverable from the display. Use the original FITS for measurements.

The export limit is 256 million display samples before building the overview.
Noisy images can produce large HTML files. Use `--bin 2` for an intentionally
smaller page, or open the native window to avoid embedding all regions.
Binning changes only the rendered picture. Selected positions stay in the
original grid. The browser creates list rows as they come into view.

Limits that matter. The detection is that of `detect`: stars and small galaxies, not faint extended light. A catalogue-only mark is a
position that a catalogue lists where nothing was detected at the threshold; it says nothing about what is there. Use `--overlay` or `--survey` to include comparison layers. Use `compare` for image subtraction. The page needs a modern
browser with canvas and `ResizeObserver`. Opening the browser by itself is done only on a computer with a display and never in CI
(`CI` set) or without `DISPLAY` or `WAYLAND_DISPLAY` on Linux: there the path is printed and the page is not opened.

## Tests

`tests/view.rs` (11 integration tests) and the unit tests of `src/view` check: the 72 detections of the published image and d6 at
50.263, 34.660; a page with no remote reference, no path of this machine and one script; the inputs left untouched under every kind
of name for the output; the opener only with a display and never in CI (a stand-in opener records what it was asked to open); saved
catalogues and their completeness; every way of refusing a report; pins; hostile names and file names; an image with no sky; blocks.
`scripts/view-browser-check.cjs` drives a real Chromium (see its header): 105 checks with local saved files and 100 with the repository inputs only, covering no request at opening and after any action, the policy refusing fetches and images, clicks at every edge pixel,
at a zoom of 108 and after pan, the sky of empty pixels against `identify`, the keyboard (Tab, arrows, Enter, `[` `]`, `/`,
copy), the copied command run for real (also for a file name with quotes and a shell expansion, which ran nothing), a phone with
touch and pinch, the clear start, the lens, the layers menu, the list and its keys, the way back, the single saved answer shown on
open, a phone with no horizontal scroll, hostile names as text, and two large fields.
