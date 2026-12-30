# Follow a position through an image series

For guided review of a folder, open [Observatory](observatory.md). For individual large frames, see [region reads](large-images.md) and their limits.

Use a desktop build. Start with a directory of calibrated images with celestial WCS.

```sh
astrocrab view night/ --window --offline
astrocrab view cube.fits --part 1 --plane 2 --window
astrocrab view night/ --session first.session.json --window
```

Files in a directory are in filename order, without recursion. Input files are read-only. HDUs count from zero, planes from one.
The third FITS axis changes fastest among the higher axes. The viewer rejects a slice whose higher axes change its celestial
transform. FITS X and Y start at one at the centre of the first pixel. A display block never changes the coordinates used to
measure a source.

| Task | Control |
|---|---|
| Next or previous exposure | Page Down or Page Up, or use the file menu |
| Choose an image extension or plane | Select the HDU from the menu. Use the bracket keys for planes |
| Compare with the last image | Press B repeatedly. Check the image names and the overlap first |
| Find a source | T opens the list. Filter, type an identifier or class, then sort by ID, signal, flux or width |
| Measure a distance | Select the first point, press R, select the second and read Measure |
| Measure local flux | Set the aperture radius under Measure. Inspect the annulus and warnings before saving |
| Change the display | Use Display for the histogram, ZScale and manual limits. Press 1 to restore original sampling |
| Align exposures | [Process → Stack](stack.md) when a folder is open |
| Preview a filter | [Process → Detail](restore.md) on an exposure or stack |
| Save the selection | Ctrl+E writes JSON. Save also offers a DS9 image region, a Siril CSV and a PNG up to 129 pixels across |
| Resume | Ctrl+S writes a session. Pass its path to `--session` with the original file or folder |

On macOS use Command for the control shortcuts. `investigate --selection` and `photometry --selection` can read an exported selection. A selection made with 0.6.3 has no plane number and refers to the first plane. Invalid plane values are rejected. The PNG is a display image, clipped at the borders. Keep the FITS for photometry.
Saved files go to the current directory and get a suffix if the name exists. A session stores the active file name, SHA-256,
HDU, plane, view, pixel, sky position if available, ruler, aperture and display settings. Reopening checks the image and WCS.
Supply the original file or folder. The viewer still accepts version 1 sessions. Version 2 comparison sessions also record the layer order, active layer, split or blend fraction, selected position and Discover state. The window checks the SHA-256 of local comparison files and any saved field report beside the primary image. If you moved them, supply one `--overlay` per local layer in order and `--field-report` for the report. Survey responses are embedded and rechecked locally. Keep sessions under 64 MiB and review their contents before sharing. Give `--catalogue` again to load a standalone local table. An unpaired detection is only relative to the loaded data.

A filtered image and its unfiltered partner share the same pixel grid. So do a stack and its count map. Switching between these paired HDUs preserves the field of view even without a WCS.

Changes to other exposures use the sky position. Detection IDs stay with the image that supplied them. The blink overlay projects a mesh with the WCS.
The inspector belongs to the active frame. This assumes accurate image headers. Check the registration with `doctor` before
interpreting motion. Without a usable transform, inspect the pixels on each image separately. Query sends search parameters
only on request. `--offline` disables the button and is retained on resume.

## Checks and timings

For a fixed-position check, open one frame as A and add the others as [comparison layers](view.md#local-depth-and-evidence). The aperture remains at the sky position on A. Use a track for a moving object.

The isolated X11 test uses the Legacy Surveys DR10 cutout in `site/sky.fits` and transformed copies. With zoom and pan the
selected point moved from (50.263, 34.660) to (57.263, 32.660) and then (34.660, 206.737) after a right-angle rotation.
Astropy recovered the same sky position. The test reopens that session, rejects three altered records, inspects a cube in
extension one, exports the selection and checks the input hashes. The interaction test uses an offline substitute for Query,
including late and failed replies. The tests ran in a network namespace without external access.

Linux Xvfb 1600 × 1000, 1280 × 800 window, llvmpipe with two renderer threads, CPU affinity 0,2,4,6, one reader thread.
A is the preceding development build with preview, B the series viewer. Paint includes launch and X11 sampling. Readout time
starts with XWarpPointer and ends when the X11 window contains the exact expected X and Y text. It includes polling and
excludes the physical display. Each median uses six launches or 80 motions per version and image.

| Input | Build | First image ms | Measured field ms | Peak MiB | Pointer median / p95 ms |
|---|---|---:|---:|---:|---:|
| 3900² float | A | 147.64 | 867.54 | 249.38 | 25.43 / 28.86 |
| 3900² float | B | 138.43 | 908.30 | 250.39 | 25.40 / 27.06 |
| 4096² integer | A | 136.47 | 496.33 | 213.55 | 20.53 / 27.28 |
| 4096² integer | B | 154.81 | 495.95 | 214.63 | 20.20 / 22.68 |

These are single-image peaks. Keeping a second frame costs additional memory. The following test keeps two decoded images
and replaces the older one on a single logical CPU with a hot file cache. Each of three runs uses 240 timed reads per
mode and a separate comparison against CFITSIO through fitsio. The first two allocations, detection and rendering are
outside the steady-state figure. No change to a fresh read is inferred. Page allocation pressure varied between runs.

| Input | p95 ms allocating each time, runs 1 / 2 / 3 | p95 ms reusing the older buffer |
|---|---|---|
| 4096² integer | 49.99 / 58.89 / 31.18 | 14.40 / 16.76 / 11.06 |
| 4096² float | 67.92 / 63.34 / 33.70 | 36.76 / 22.99 / 16.51 |
| WISE 02659r140 W2 | 3.21 / 3.04 / 1.60 | 1.63 / 1.49 / 0.81 |

See [measurements](series-data/) and [reader controls](reader-latency.md). The scripts in `scripts/reader-ab/` give the
required arguments at the top. Run `session.py`, `window.py`, `pointer.py` and `paint.py` in a fresh virtual X display without a
window manager. `pair.py` takes the release build of the reader-ab harness. No timing is a test assertion. These measurements
do not establish GPU performance or desktop behaviour on other operating systems.

## Diffuse light on one frame

Use `astrocrab view frame.fits --deep light.json` with the [deep](deep.md) report from that file and plane. A positive or negative footprint has its own layer. The inspector reads the pixel under the click separately from any nearby point source. Changing a plane removes the layer. Reopening its matching plane rechecks it. Give the report again when restoring a saved session.
