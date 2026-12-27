# view: open an image in your browser and pick a source

`astrocrab view photo.fits --html` writes one local HTML page and opens it in your default browser. The page shows the image, the sources
that `detect` measures in it and, if you give it a saved catalogue, the objects that the catalogue lists there. You can zoom to a
point, pan, invert the brightness, hide the detections or the catalogue objects, choose a source by name or by click, and copy the
`astrocrab identify` command that asks the services about the exact point. It is the light, portable way to look at a field: no
server, no installation, no graphics library in the binary, and it works over a copy of the file on any computer that has a browser.
The native window of the desktop builds is the [desktop viewer](desktop.html) of the manual.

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

1. it is the JSON report of `identify`;
2. its image has the SHA-256 of the file that is being viewed (and the same part);
3. its pixel is inside the image;
4. if it measured a source, that source is among the detections found now: the same name, the same pixel to 0.01, the same sky
   position to 0.05 arcsecond; the position it asked the services about is that source's or that pixel's; and the position that
   the answers are for is the one it asked about;
5. if it measured no source, it is about the pixel, and the sky position it gives for the pixel agrees with the grid of this image
   (to 0.05 arcsecond plus the grid's own error). It then appears as a pin at that pixel and is not attached to any source by being
   near it.

What is taken from it is each record that each service listed (with its separation, class, kind and link) and the coverage of each
service: matched, no match, no answer, not covered, no match with coverage unknown. A service that did not answer stays "did not
answer"; it never becomes "no match". What is not taken: its host, its verdict, its groups of aliases and its own measurement of the
source. They answer one question and would claim more in the field than the field supports. The measurement shown is always the one
made in this view. Two reports of the same source are shown as two blocks, each with its own date, not merged. Two entries of
the same service stay two rows (NED lists COSMOS 1622959 and COSMOS 1622958 near d6 of `site/sky.fits`; they are two rows).

## What the file keeps from your machine

The page contains an overview and, for larger fields, embedded PNG tiles. It includes float32 pixel values for unbinned images up to one million pixels,
the marks, the notes and the saved reports it joined. It does not contain the folders of any file (names only), the header of the
FITS file, observers, dates other than those of the saved answers, or anything about the session. Every name and text from a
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
position that a catalogue lists where nothing was detected at the threshold; it says nothing about what is there. The images of the
survey cutouts and the comparison with a reference are not in the page (use `cutout` and `compare`). The page needs a modern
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
