The desktop viewer is a native window that opens when you run `astrocrab view` on a FITS image, in a build made with the `desktop`
feature. It shows the same field as the [browser page](view.html): the image, the sources that `detect` measures, the catalogue objects you
saved, and the measurements of any pixel you click. It is a viewer, not a classifier. It does not say what a source is.

## Start

```sh
astrocrab view sky.fits
```

[sky.fits](../sky.fits) is the real Legacy Surveys cutout of this site. The window opens on your computer, reads the file in place
and writes nothing over it. It opens with the detections already calculated and the marks hidden, so the photometry is clear. Turn
them on from **Marks** (detections, catalogue, labels). Zoom with the wheel, pan by dragging, and click a source or any pixel to read
its measurements and its sky position. Nothing is asked of any service when the window opens or while you move the pointer.
To ask the catalogue services about your selection, press **Query services** (`Q`): this needs your action. `--online` instead asks once for the whole field before the window opens. To forbid any request, give `--offline`.

![The native window of Astrocrab showing sky.fits with source d6 selected: the image on the left and, on the right, the Query services button and the rows of a saved answer from DELVE, NED and Legacy.](../desktop-view.png)

The window as it opens with `astrocrab view sky.fits --identify sky-d6.json`. The report (`sky-d6.json`, made with `astrocrab identify`) is local and is not distributed.
The catalogue rows (DELVE, NED and Legacy) under the **Query services (Q)** button are a **saved answer** of 26 December 2026, 15:21 UTC, as the card says ("nothing was asked now"). They come
from the catalogues through that report, not from the image alone, and a new query varies with the day and with which services answer.
Image: [Legacy Surveys / D. Lang (Perimeter Institute)](https://www.legacysurvey.org/acknowledgment/), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/),
cut to 256 × 256 pixels from DR10, band r. The grey levels, the orange ring and the label d6 are added by Astrocrab.

Image credit: [Legacy Surveys / D. Lang (Perimeter Institute)](https://www.legacysurvey.org/acknowledgment/), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). `sky.fits` is cut to 256 × 256 pixels from Legacy Surveys DR10, band r, and is otherwise unmodified. Any grey-level stretch, circle or label shown in a viewer or picture is added by Astrocrab, not part of the image.

## Which download has the window

| Download | Window |
|---|---|
| Linux x86_64 and ARM64, `unknown-linux-gnu` (built on Ubuntu 22.04, glibc 2.35) | yes |
| macOS Intel and Apple silicon | yes |
| Windows x86_64 | yes |
| Linux x86_64 and ARM64, `unknown-linux-musl` | no: command line and HTML page only |

`cargo install --git https://github.com/Adrihp06/astrocrab --tag v0.6.3 --locked --features desktop astrocrab` builds the desktop
version. The same command without `--features desktop` builds the version for servers. See [Install & update](install.html).
Check what you have with `astrocrab view --help`.

## Window or page

| You want | Command |
|---|---|
| The window (desktop build with a screen) | `astrocrab view sky.fits` or `astrocrab view sky.fits --window` |
| An HTML page to keep or share | `astrocrab view sky.fits --html`, or `-o review.html`, or `--no-open` |
| Nothing asked, whatever is pressed | add `--offline` |

`--window` opens the window or fails and says why: it never writes a page instead. Without options, a desktop build with a screen opens the
window. If there is no window (no `DISPLAY` or `WAYLAND_DISPLAY`, a CI run, or no OpenGL context), it says why on the standard error and
writes the HTML page instead. `--html`, `-o` and `--no-open` never need a graphical library and never start a window. A build without the
`desktop` feature has no window: `--window` fails and says how to build one.

The page can also join what you saved before, and it is the one to share:

```sh
astrocrab view sky.fits --no-open -o review.html           # write a page, open nothing
astrocrab view sky.fits --catalogue field.json             # use a catalogue you saved before
astrocrab view sky.fits --identify d6.json                 # join a saved identify report
astrocrab view sky.fits --online --no-open -o review.html  # ask the services once, keep the page
```

An [offline example](view-example.html) of the page for `sky.fits` is part of this site: what it shows was calculated before and saved
in the file. It is a view of the example, not of your data.

## What is precalculated and what you ask

| Where | What | Needs a network |
|---|---|---|
| Web example on this site | The detections, saved catalogue and one saved report of `sky.fits`, shown by a page that makes no request | No |
| Your installed program | Detections of your image, always | No |
| Your installed program | A catalogue you saved (`--catalogue`) or a saved identify report (`--identify`) | No |
| Your installed program | **Query** in the window, `--online`, or the `astrocrab identify` command | Yes, search parameters only |

The window never uploads your image. A question reaches the services only when you press Query, or give `--online`, or run the
`identify` command yourself. What is sent are the search parameters of that command: the sky position and search radius, and the date, observatory or name if you gave them or the command uses them. Never pixels. The window runs the same
query as `astrocrab identify`, so its answer is the one of the command line, shown with the same groups and the same services.

## Keyboard and mouse

The mouse works in the window as above (wheel to zoom, drag to pan, click to select). The keys below are those of the browser page;
`astrocrab view --help` and the window's own help are authoritative where the window differs.

| Key | Does |
|---|---|
| Arrows, Shift | Move the pixel cursor (10 pixels with Shift) |
| Enter | Select the pixel under the cursor |
| `+` `-` `0` | Zoom in, zoom out, fit |
| `[` `]` | Previous or next source |
| `I` `D` `C` `L` | Invert, detections, catalogue, labels |
| `/` | Find a source by name |
| `Q` | Ask the services about the selection (window only) |
| `Ctrl+E` | Save the selection (window only) |
| `?`, Esc | Keys; back to the list |

The first pixel is 1,1 as in the FITS standard, and y grows upwards. A click reads the pixel under it, and when several sources are
near it the viewer lists them and does not pick one.

## Reading a source card

The card shows what was **measured in your image** (centroid, S/N, width, ellipticity, flux in image units) apart from what each
**catalogue lists** (object, class, separation, link), with who said it. A catalogue magnitude is never mixed with your measurement. A
nearby entry is a coincidence of positions and not an identification. If a service did not answer, the card says so and says that a
missing object then means nothing.

## Data and privacy

- The image is only read. It is never written, and a page is never written over a FITS file or over a file that is not a page of this command.
- The window and the page make no request of their own. Links to catalogues are ordinary links that you click.
- `--online` and the copied `identify` command send the **search parameters** (position, radius, and date, observatory or name where used) to public services (SIMBAD, NED, VizieR, Legacy Surveys and others,
  listed in [Network & privacy](operations.html#network-and-privacy)). The pixels, the header and the file name stay with you.
- A saved page holds the image as a picture and the marks. It has no folder names and no header, and it carries a content security
  policy that makes the browser refuse any request.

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
| The window is slow with a very large image | The picture is shown in blocks above 16 megapixels. Use `--bin N` for a smaller page. |
| Linux: the binary does not start | The gnu build needs glibc 2.35 or newer (Ubuntu 22.04 or later). On older systems use the musl download for the HTML page. |
| Linux: "cannot open a window" | The window loads libX11, xkbcommon and OpenGL (or EGL) when it runs. Install them, or without a GPU use Mesa's software renderer. The static musl build cannot show windows. |

Alternatives: the [browser page](view.html), [annotate](annotate.html) for a PNG, or [DS9 and Aladin](interchange.html).

## Command help

See the generated [view help](cli-view.html), which is captured from the command line of this release.
