# Inspecting large FITS images

The desktop viewer uses region reads automatically when the selected plane contains at least 32,000,000 pixels. The threshold is based on the width and height in the HDU, even in a cube or a tile-compressed FITS. A file with many small planes continues to open one plane at a time.

```sh
astrocrab view mosaic.fits --window --offline
astrocrab view mosaic.fits --center 6250,7500 --zoom 1 --threads 1 --offline
astrocrab view cube.fits --part 1 --plane 5 --window --offline
astrocrab view site/sky.fits --tiles --offline
```

Use a build with the `desktop` feature and a display. The optional `--tiles` switch forces the same path on a small file. Use `--full` to load and analyse the entire plane if enough memory is available. The switches require a window. An explicit HTML export still runs the full analysis. With a desktop build, an unavailable window will no longer trigger an automatic HTML export of a large image.

## Working in the window

- **F** fits the field. The initial preview samples the image. While the footer says **Preview**, the window already accepts clicks, zoom and pan. After **Region reads** appears, the visible tiles have finished refining. At fit, every original pixel contributes to the final display. This can involve reading the entire plane piece by piece.
- **1** shows one detector pixel per physical display pixel. Drag to pan, or zoom around the pointer with the wheel. To go straight to a known area, use `--center X,Y`. It defaults to 1:1, and avoids the work of rendering the whole field at fit.
- Click to read the original pixel value. FITS pixel (1, 1) is at the lower left. The inspector uses the original header transform at the clicked position. Unsupported WCS leaves pixel coordinates available. The selection JSON includes the integer pixel coordinates and the value. Missing values are null in JSON.
- **Display** adjusts contrast and black and white levels. Auto, ZScale, the initial percentile cuts and the histogram use a fixed sample across the field. Very sparse features may fall outside that sample. Use **Min / max** to scan all finite pixels of this plane in bounded strips, or supply `--limits BLACK,WHITE`. The latter also gives a reproducible mapping across views. **I** inverts brightness.
- **Measure** reads the original aperture and its sky annulus in a small rectangle. The ruler, PNG cutout, region and CSV exports use the same coordinates as the normal viewer. A filtered display product retains its measurement restrictions.
- **Q** starts a point query only on request, with a usable WCS and without `--offline`. The local source search uses at most 513 × 513 pixels. The result is checked against the file, HDU, plane, requested pixel and local measurement or sky position. For whole-field detection, processing and catalogue matching, load the plane as described below. To start the window with overlays, `--online`, detection settings or `--bin` greater than 1, use `--full`.

Opening, zooming and panning do not require a checksum. The first selection JSON, saved measurement, session or point query needs the file SHA-256. It streams the originally opened file descriptor and caches the result. A session restore also checks the checksum before restoring the position. On slow storage, the first save can take time. Keep the input unchanged while it is open. Reopen the image after editing it or replacing the file. The viewer checks size and modification time and, on Linux, macOS and Windows, the identity of the file at that path before exporting, even for DS9 and Siril.

## Load one plane for analysis

Open **Field** (**G**) or [**Tools**](view-actions.md) (**A**). Check the dimensions and memory estimate, then choose **Load full plane**. This option is available for measurement planes up to 64,000,000 pixels, including smaller images opened with `--tiles`. Above that limit, continue inspecting regions or start a separate `--full` session if enough memory is available.

The estimate includes a 256 MiB allowance for the viewer plus 16 bytes per pixel for the float32 plane and working space. It is a planning estimate. Crowded fields, compression, graphics memory and subsequent analyses can increase peak use.

The panel shows the file check, pixel read and local detection stages. You can still pan and zoom while the reader works in the background. Closing the panel leaves the reader running. Wait for it to finish before changing frames or starting another analysis. The viewer checks the original file, HDU, plane and SHA-256 before switching. It keeps your pixel selection, ruler, viewport and display settings. Automatic levels can change because they now use the full plane. The window keeps its offline setting. Solving, querying catalogues and saving reports require a separate action.

The load applies to this plane only. If Field produces a calibrated copy, **Original** returns to the loaded plane. Selecting another file, HDU or plane uses your original reading mode. A saved session restores the viewport without authorising a full load.

## Access and memory

The window keeps an open FITS reader. A sample of up to 512 × 512 pixels is taken from selected rows, decoding up to 8,388,608 values for the sample. This sample never supplies an inspected value. Each inspection asks the reader for the original pixel as a double, with FITS scaling, blank handling and the same Pan-STARRS conversion as the standard reader. Display and photometry use 32-bit floats.

The rendering worker reads only regions intersecting requested tiles and their filter borders. It reuses up to 16 MiB of recent decoded pixel arrays at the two finest levels. Larger reductions stream strips of at most 524,288 pixels, or a single compression tile if larger. A tile has 256 × 256 output cells plus at most one neighbour on each side for interpolation. At reduced scales each cell averages the stretched values, with transparent contributions from missing pixels. Edge cells use their actual area. Panning or changing contrast cancels obsolete work at strip boundaries.

The texture cache holds at most 256 tiles, normally the visible set plus up to 32 neighbours. The worker queues at most 16 jobs and 16 results. If a very large viewport would exceed the texture limit, the viewer uses a coarser level. These limits apply to the caches. The window system, graphics driver, decompressor and operating system use additional memory.

For tile-compressed FITS a single pixel can require decoding a whole storage tile. The preview limits the total number of storage pixels decoded to 8,388,608, counting all planes within each tile. Large tiles can therefore give a coarse preview. The viewer samples additional values from those same tiles for the display levels. Full scans split at storage boundaries so that each physical tile is decoded once per scan. Two neighbouring display tiles can require the same storage tile. The reader groups at most 8 MiB of compressed data in one read, or reads one individual tile if it is larger. Storage tiles above 1,048,576 pixels and compression table rows above 1 MiB are refused in this mode.

External gzip streams lack random access. Decompress a `.fits.gz` file before using `--tiles`. The automatic desktop path allows gzip files up to 128 MiB expanded in memory. Larger streams require decompression or explicit `--full`. Each image axis must be between 1 and 16,777,216 pixels.

## Reproducing the checks

The Rust tests check byte counts on a virtual 100 Mpx plane, storage boundaries on a 262,144 × 1,024 panorama, file replacement, fractional display scales, flattened cube indexing, masked and scaled pixels, partial tiles, cache eviction and comparison with the eager renderer. They also verify WCS and point report matching offline.

```sh
cargo test --locked --features desktop --lib view::native::large
cargo test --locked -p crabfits one_row_across_a_virtual_gibibyte
cargo build --release --locked --features desktop
```

For the interaction test, use a private Linux X11 display with at least 1280 × 800 pixels, display scale 1, xdotool, NumPy, Astropy and Pillow with XCB. Set `TMPDIR` to a scratch directory with room for a 400 MB file. The script creates and removes its own 10,000 × 10,000 float32 FITS. It drives only the test window and runs offline.

```sh
WINIT_X11_SCALE_FACTOR=1 LIBGL_ALWAYS_SOFTWARE=1 \
  xvfb-run -a -s '-screen 0 1650x1050x24' \
  python3 scripts/check-large-images.py target/release/astrocrab --samples 30 --open-samples 20
```

To test switching readers in the same window, use the same dependencies and a new scratch directory on a private display without a window manager. The script checks a cube, a local catalogue fit, a changed file, the 32 Mpx automatic threshold and a frame above the 64 Mpx limit.

```sh
LIBGL_ALWAYS_SOFTWARE=1 xvfb-run -a -s '-screen 0 1650x1050x24' \
  python3 scripts/check-view-full.py target/release/astrocrab new-scratch-directory
```

Append `--wide` to `check-view-full.py` to load a synthetic 8000 × 8000 FITS and measure it with Field. The test checks the file hash and searches for all 100 injected stars within 0.2 pixels of their known positions. Noise can produce extra detections. A debug build can take several minutes.

The large-image script compares the native display and panned display against the generated file, checks the selected value and the Astropy WCS and verifies the saved file hash. It measures startup, pan, inversion and ZScale changes with one FITS reader and one llvmpipe worker. Times run through the viewer's tile-ready notification, including input dispatch for interactions. They exclude the final swap to the monitor. Peak RSS is Linux `VmHWM` for the viewer. The separate 1:1 startup test checks the process's logical bytes read, including non-FITS reads, before any full-field image or checksum is requested. These are warm-cache tests. Timing and driver memory vary by machine.

To check compressed reads, add `--compressed` to the Python command. This runs only the 1:1 startup test on a synthetic 8192 × 4096 signed 16-bit image with 256 × 256 RICE_1 tiles. Each run compares 512 × 512 displayed pixels to the random input array before compression and checks that logical reads stay below the file size.

## Checking a click across display scales

At 1:1, the native window places image-pixel boundaries between physical display samples. The pointer, rendered frame, annotations and blink use the same grid. The requested viewport stays unchanged when saved. Below 1:1 an area on screen may represent several detector pixels.

The following test uses a high-frequency synthetic plane and a private X11 server. It compares each click and the 250 × 250 samples around it to the original array at 100%, 125%, 150% and 200% scaling. It exercises both `--tiles` and `--full`. It uses the Python dependencies above and needs a large enough display to fit a 2560 × 1600 physical window.

```sh
LIBGL_ALWAYS_SOFTWARE=1 xvfb-run -a -s '-screen 0 2800x1800x24' \
  python3 scripts/check-view-picking.py target/release/astrocrab
```

## Measurements in the development build

These times include window startup for each new process. They answer how long it took to inspect a known position at 1:1, with explicit black and white levels. They are separate from the [reader benchmarks](readers.md) that decode a whole image without a window.

| Plane and action | Runs | Median ms | p95 ms |
| --- | ---: | ---: | ---: |
| 10000 × 10000 float32, open a region | 60 | 268.41 | 319.10 |
| Same plane, pan 300 pixels | 62 | 34.94 | 47.37 |
| Same plane, invert | 62 | 43.88 | 57.66 |
| Same plane, change ZScale contrast | 62 | 46.77 | 64.01 |
| 8192 × 4096 RICE_1 int16, open a region | 60 | 250.94 | 288.17 |

On the 100 Mpx plane the viewer read at most 25.31 MiB of logical data at startup and reached 144.74 MiB peak RSS. The longer session reached 158.19 MiB. The initial fit with automatic levels took 2.73 s in one trial, including the full pass in strips. Opening a compressed region took up to 34.98 MiB of logical reads and 143.59 MiB peak RSS. The two inputs differ in size, type and content, so their times cannot isolate the effect of compression.

The release-profile desktop build ran on a shared Ryzen 7 7735U with Linux, Xvfb and software OpenGL. The whole test inherited affinity to logical CPU 8. The FITS reader and llvmpipe each used one worker. The one-minute system load went from 9.63 to 9.52 in the uncompressed startup batch and 8.67 to 7.37 in the compressed one. These are warm-cache observations on this host. To repeat, prefix the display command with `taskset -c 8` on a host with that CPU available, use `--samples 62 --open-samples 60` and rerun with `--compressed`.

The full-plane and regional renderers both passed all 40 clicks across the four display scales. The 2,500,000 sample comparisons, including overlap, had zero maximum grey-level error. The separate 100 Mpx pan and aperture checks also had zero measured error. These are synthetic rendering controls. They do not measure sensor resolution or establish the accuracy of sky positions in a real observation.

Download the startup samples and controls for the [100 Mpx image](imaging-data/view-100mp.json), the [RICE_1 image](imaging-data/view-compressed.json) and the [display scale checks](imaging-data/view-picking.json).
