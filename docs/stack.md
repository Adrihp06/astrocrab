# Align and stack exposures

Use `astrocrab stack` to combine repeated exposures of the same field. The first file sets the pixel grid. The output contains the combined image and an exposure count for each pixel. Processing stays on this computer.

## Try five exposures

Extract the ZIP from the [five-frame lesson](manual/night.md) and open a terminal in its `practice` directory. Write the result outside the directory of input images.

```sh
astrocrab stack night/ --combine clipped -o field.fits --json
astrocrab view field.fits --offline
astrocrab view field.fits --part 1 --offline
```

The exercise produces a 208 × 208 image. All 43,264 pixels have a finite result. At 28,988 positions all five samples contribute. A lower count can mean a shift at the edge, a missing value or a rejected sample. A transient can be rejected too. Check the original frames separately when looking for change.

On the desktop, run `astrocrab view night/ --offline`. Choose the reference exposure, open **Process → Stack** and check the files to include. Pick the registration and combination rules. **Stack exposures** creates a new file in the current directory. Use **Open result** and the HDU menu to inspect the image and the exposure count at the same location.

## Choose a registration method

| Input | Option | What to check |
| --- | --- | --- |
| Similar images with trustworthy sky coordinates | `--align wcs` | Check the stars first with [doctor](doctor.md). A small interpolation error only checks the coordinate calculation. |
| Several common stars and only a translation | `--align stars` | Inspect the number of matches and the residuals. Rotation, scale changes and optical distortion require a different solution. |
| A moving or very bright isolated object | `--target X,Y` | Click its centre in the first frame. The background may trail. A single target cannot verify rotation. |
| Already registered arrays | `--align none` | Every array index must refer to the same location. No alignment is checked. |

Without an override, **Auto** uses the first image's supported celestial WCS when available. It then requires a suitable WCS on each other frame, with a centre scale ratio between 0.99 and 1.01. Otherwise it looks for a dominant extended source or a group of common stars. A failed fit stops the stack. Choose a method explicitly when the headers are unreliable. The WCS method maps coordinates with bilinear interpolation and requires a sampled interpolation error below 0.02 pixel. It makes no correction for pixel area or the instrumental point spread function.

The translation search measures centres above the local frame's estimated sky and keeps up to 128 bright, compact or round components away from the border. The star fit requires at least three one-to-one pairs, at least a quarter of the smaller list and a residual RMS of at most 0.6 pixel. A competing translation with similar support causes a refusal. On the example above, `--align stars` independently puts frame 02 on frame 01 with 15 pairs, a shift close to (−7, +4) pixels and an RMS of 0.017 pixel.

For a planet, use the centre in the first image. FITS pixel (1,1) is at the lower left. Keep `--target` separate from `--align`.

```sh
astrocrab stack first.fits second.fits third.fits --target 512,490 --max-shift 24 --integer -o planet.fits
astrocrab view planet.fits --center 512,490 --zoom 3 --offline
```

Translations default to bilinear resampling. **Whole-pixel translations** or `--integer` rounds the measured shifts and avoids that smoothing. It forces the translation path in Auto and cannot be combined with WCS or None. Positive shifts move the input towards increasing FITS X and Y. The search radius defaults to 128 pixels. Reduce it to exclude a similar neighbour. There is no wrap at the borders. Record `shift_px` and `applied_px` separately if you need to quantify rounding.

## Combine and inspect

* **Mean** averages finite values in float64 with equal weights. It processes one input at a time and is the usual choice for a few clean exposures.
* **Median** takes the middle of the finite samples. For an even count it averages the middle two. This avoids giving a single extreme value much influence.
* **Clipped mean** needs at least three input frames. It discards samples beyond `--sigma` times 1.4826 times the median absolute deviation from the median, then averages the survivors. The default is 3.5. If the deviation is zero only samples at the median survive. Where fewer than three samples are available, all finite values are used. With small stacks, inspect rejections individually.

The last two methods hold the registered frames in memory. Their sample array is limited to 512 MiB, in addition to the current input and working storage. Increase `--min-count` to require more support. Positions below it become NaN while the count remains available. The default is one.

HDU 0 (`STACK`) holds the float32 result. HDU 1 (`NEXP`) holds counts after rejection. Provenance includes the input file hashes, HDUs, planes and registration history. The stack has no single observation date. `--json` writes an `astrocrab.stack` summary with file paths, shifts or WCS checks, coverage and warnings. Review the paths before sharing it.

## Limits

Use calibrated, equally exposed frames of the same size, band, units and scale. Known conflicting filters, units or positive exposure times are refused. Missing values produce a warning. A header can be wrong. Check pixel scale yourself for a translation. The command performs no bias subtraction, flat fielding, background matching, weighting or flux calibration. Duplicate paths and aliases are refused. Keep only independent exposures in the input folder.

Directories are read in filename order without recursion. `--part` selects a zero-based HDU. `--plane` selects a one-based plane consistently across inputs. Use new uncompressed `.fits`, `.fit` or `.fts` output names. Stacking improves the signal relative to random noise. Interpolation also correlates the noise. Neither result establishes higher angular resolution. For a separate, labelled visual enhancement, use [restore](restore.md).
