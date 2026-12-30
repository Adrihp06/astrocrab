# Review a night in the native window

Use a desktop build and a folder of calibrated FITS exposures of one field. You need a celestial WCS for each image, individual UTC times and exposure lengths for repeat checks, and changes of pointing to test for detector defects.

```sh
astrocrab view night/ --window --offline
astrocrab view night/ --window --offline --catalogue catalogue.csv
```

Open **Observatory** in the header or press **O**. Enter a local catalogue path or drop the table into the window. A CSV with `ra,dec,name` in degrees works, as do the local formats in [annotate](annotate.md). The path from `--catalogue` is filled in for you. Leave it empty to inspect repeats and motion without checking a catalogue.

Press **Scan exposures**. The window runs [investigate](investigate.md) locally across the files opened by the viewer, in filename order, using the active HDU and plane for all files. The initial minimum S/N is 5, with at least three connected pixels. The automatic match radius is 1.5 times the median pixel scale. A supplied `--threshold` or `--match-radius` sets the corresponding initial control. Reopen the folder after adding or replacing exposures.

Observatory makes no catalogue requests. Q is disabled while it is open. The rest of the [viewer](series.md) keeps its normal query policy. Use `--offline` to disable live queries throughout the window. Esc cancels an active analysis. With no analysis or blink running, Esc returns to the inspector.

## Inspect the evidence

To inspect a candidate outside the night scan, open its FITS and add the references in **Compare**. The [local 5σ estimate](view.md#local-depth-and-evidence) helps distinguish a shallow exposure from one worth checking for a change. The viewer grades do not alter the night report.

The first nonempty queue opens, starting with **For review**. Use the queue menu, left and right arrows, or click a position in the current queue. The orange number belongs to this scan. Click the number in the panel to centre the target again. Page Up and Page Down switch files. A click on an exposure row jumps to that exposure, even when some files were skipped.

| Queue | Interpretation |
|---|---|
| For review (V) | Clean, dithered repeats with a local lookup and no counterpart, using the same checks as `investigate --review` |
| No local match | Positions with no entry in the supplied table, including single detections and possible artefacts |
| Repeats | Clean repeated positions, including those near a catalogue entry |
| Motion (M) | Positions with nearby track detections, including ambiguous associations |
| All positions | The complete scan, including flagged, unchecked and ambiguous positions |
| Saved / Drafts | Decisions already saved / edits held in the window |

The **Marks** menu has separate settings for Observatory. D shows the scan detections near the seed on the active exposure, C shows the scan catalogue neighbours as green diamonds and L shows their labels. The inspector's layers return when you close Observatory. During a blink the markers disappear on the reference frame.

**Evidence** shows the local associations, per-exposure states and S/N. Hover over an exposure for detector coordinates, width and flags. Open **Scan details and limits** to check rejected inputs, exposure exclusions and incomplete lookups. The clean count uses eligible exposures only. Shared pixels, repeated identifiers, overlapping times and suspected shared noise can exclude a frame. Incoming WCS errors can bias every association. Verify registration and calibration with [doctor](doctor.md).

A missing entry is relative to the supplied data. Local tables can be incomplete, shallow, out of date or in another passband. A positional coincidence can also hide a transient. No queue or decision establishes novelty.

## Follow one object

- **Light curve** runs [photometry](photometry.md). Set the aperture radius in original pixels and press **Measure**. Orange marks the aperture and cyan the sky annulus. The chart uses actual elapsed UTC and plots eligible measurements with uncertainties when available. Click a point to open its image. Check **Measurements and flags** for missing, flagged or excluded points. Signed flux is in the image units. Varying exposure lengths and atmospheric transparency can change it.
- For relative flux, type or drop a comparison-star table in **Light curve** and measure again. Each instrument, passband and pixel unit has its own set. Relative flux divides the target flux by the comparison sum and then by the median ratio. Unknown filters, unreliable comparison stars or suspect target apertures can leave the relative series empty. Measurements hold the original sky position fixed, including for a moving candidate.
- **Reference** accepts a local FITS file. Choose an earlier, independent exposure of the same field in the same band. Select its HDU and plane if needed, then compare against the open exposure. The two 65 × 65 finder charts show science on the left and reference on the right, with north up and east left. Each uses its own display stretch and nearest pixels through the header WCS. The [comparison](compare.md) independently registers the stars, matches the PSF and subtracts the reference. Listed residuals within the scan radius are shown with their sign, significance and flags. Positive means brighter in the science image. Inspect warnings and rejected subtractions. A missing residual can reflect masks, depth or poor overlap.
- **Motion** projects measured track members through the open image's WCS. Cyan numbers identify exposures. Select a row to follow the orange marker. The screen needs four detections when four eligible dates exist, otherwise three. It tests linear tracks up to 1800 arcseconds per hour. Check the fit scatter. When tracks cross, several detections compete, the seed is stationary or the fit is ambiguous, the marker stays at the seed. The report lists nearby track IDs without assigning a trajectory. A slow or curved path can be missed. Verify the [motion](moving.md) and any proposed identity separately.

## Save a decision or a report

Pick a classification, add a note of up to 4096 characters and press **Save decision**. **Dismiss** records a dismissal with the current note. Both leave the object available for inspection. Unsaved drafts survive navigation in this window. Use **Undo** to return to the last saved value. Re-running the same scan restores drafts to the same objects. For a different scan, first save or undo those drafts. Closing the window loses drafts.

If another window saves a different object, your save proceeds with a new file number. If it changes the same decision, compare the latest text with your draft. Choose **Save my draft** to add your version or **Undo** to accept theirs.

Each save creates a new `astrocrab-…-NNNNNNNN.review.json` in the working directory. Scan again from the same directory to restore decisions. The scan identity includes file names in order, FITS and catalogue SHA-256 values, HDU, plane, analysis controls, UTC and exposure provenance including decoded-pixel hashes. The reader also checks the position, object number, state and record checksum. It ignores damaged or unrelated records and keeps the latest valid decision for each position. Checksums guard against accidental changes. They do not authenticate the reviewer. The files are independent of Ctrl+S viewer sessions.

**Export HTML** creates a separate, self-contained scientific report for the current object. It includes the decision and its saved or draft status, coordinates, detection history, catalogue and motion checks, exposure hashes and exclusions, and a JSON data section. It also includes the last measured curve and comparison for this object if available. **Export before changing objects or repeating an analysis** to keep those optional results. Only the decision and note reload on a subsequent scan. Review file names, catalogue details, notes and images before sharing. Neither saving nor exporting replaces an existing file. If you cancel a new measurement or comparison, or it fails, the panel and report identify the previous result and keep its settings.

Reviews and reports appear under their final names only after all bytes are written. Use a writable working directory with hard link support. If your share or removable drive lacks that support, start Astrocrab in a local folder and open the exposure folder by path.

The window checks all scan hashes, including the catalogue and other exposures, before and after each measurement or comparison and again before writing. If a file changed, reopen the data and repeat the scan. Use a fully loaded science image below 32 million pixels per plane. Decompress external gzip streams that expand beyond 128 MiB. A child report over 64 MiB or a file list longer than the operating system accepts requires a smaller set. Large analyses can use substantial memory.

## Reproduce the practice run

Unpack [night.zip](../examples/night.zip) and start in `practice/`. The five exposures, times and objects are synthetic. Keep the exercise offline.

1. Open `astrocrab view night/ --window --offline --catalogue catalogue.csv`. Press O and scan. The default controls give one position for review near RA 150°, Dec +2°.
2. Measure with `comparison.csv` and a radius of 5 px. Relative flux is about 1.015, 1.000, 1.007, 0.752 and 0.754.
3. Click the fourth point, compare against `night/01.fits` and inspect the negative residual and subtraction warnings. Save your note and export the object report.
4. Press M. The moving spot travels about 480 arcseconds per hour. Select its second exposure and compare the marker to the cyan path. Rescan to verify that the saved decision remains with the first object.

On a private Linux X11 display with no window manager, a 24-bit screen at least 1600 × 1000, scaling 1, xdotool, xwd and Pillow, run the interaction check with a fresh output directory.

```sh
python3 scripts/science/observatory_window.py target/debug/astrocrab check-observatory
```

The check drives two desktop windows and reads their output. It verifies the projected track, scan layers, retained results after a failed retry and recovery of conflicting decisions. It also checks that changing a test catalogue or another exposure blocks comparison and that the original input hashes are unchanged.
