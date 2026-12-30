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

## Calibrate a single frame or a series

Place the masters outside the science directory. Use a combined bias, a bias-subtracted dark current master and an already calibrated flat. Match detector geometry, gain, readout mode, temperature and filter where applicable. A master dark which still includes bias would subtract the bias twice. [The CCD reduction guide](https://www.astropy.org/ccd-reduction-and-photometry-guide/notebooks/01-05-Calibration-overview.html) explains how to prepare the masters.

```sh
astrocrab calibrate raw.fits --bias bias.fits --dark dark.fits --flat flat.fits -o calibrated.fits
astrocrab stack raw/ --bias bias.fits --dark dark.fits --flat flat.fits --cosmic-rays -o combined.fits
```

Use one command or the other for a given calibration. Each requested correction is applied before registration. For a raw value R, bias B, dark current D, exposure ratio t and flat F the result is `(R − B − t D) × median(F) / F`. The dark is scaled by the ratio of exposure lengths in seconds. Use `--dark-seconds` only if the dark header lacks EXPTIME. Scaling assumes linear dark current and does not model glow or temperature changes. Omitted corrections are skipped. The median uses finite positive flat samples and requires a majority of valid samples. During calibration nonpositive flat values, non-finite results and input samples at a known saturation level become NaN. The program checks available header metadata and prevents reapplying masters to a calibrated output. Science inputs marked as combined exposures are refused for calibration. Master images may themselves be combined. Exposure identifiers are retained on single-frame output so repeat checks can still recognise two reductions of the same acquisition.

Bias and dark subtraction accept integrated detector units such as ADU, DN, counts or electrons. A rate such as ADU/s would already contain an exposure-time correction and is refused. When BUNIT is missing check the units yourself, including on the masters. In the native stack panel, leave the dark exposure blank to read EXPTIME or enter a positive duration in seconds if the keyword is absent.

## Choose sharp exposures

For short planetary exposures, select the disk in the first frame and set a realistic motion limit. A full reference frame can supply the grid even if its pixels are later dropped. Inspect the selected samples before drawing conclusions about small features.

```sh
astrocrab stack planet/ --target 512,490 --max-shift 20 --keep-fraction 0.3 --weight sharpness -o selected.fits --json
```

The optional `--keep-fraction` (also `--lucky`) ranks frames by gradient power relative to signal power above the sky, after a 3 × 3 median for isolated defects and a noise correction. It rounds the retained number upwards. At least two exposures must remain. This is a whole-frame sharpness score. It can select a bright, noisy or rapidly changing scene. It makes no claim to diffraction-limited imaging. Use equal weights to avoid weighting by appearance, or `--weight inverse-variance` to weight by the reciprocal of the measured sky noise variance on comparable calibrated frames. The greatest weight is 1.

With `--cosmic-rays` a mean rejects positive contributions more than six times the larger of the robust temporal scatter and the frame noise above the median. It needs three contributors at that location. A small numerical floor protects constant regions. The rule can discard a real transient, a moving object or a sharp core. Keep a second unclipped series for transient searches. Use `--combine clipped` instead for two-sided rejection. The JSON count is the number of rejected contributions on the output grid, not the number of physical particles.

## Combine dithered samples

```sh
astrocrab stack dither/ --align stars --drizzle 2 --pixfrac 0.8 -o finer.fits --json
astrocrab view finer.fits --part 1 --offline
astrocrab view finer.fits --part 2 --offline
```

Drizzle distributes a square drop of side `--pixfrac` (0.1 to 1 detector pixels) over an output grid 2, 3 or 4 times finer per axis. The first frame supplies the sky grid. The input must show fractional shifts on both axes. Rotation, scale changes and non-translational WCS mappings outside the 0.01 input-pixel tolerance at the control points are refused. A smaller drop can leave holes. The reported phase count groups shifts within 0.05 pixels modulo whole-pixel motion. Axis diversity alone cannot guarantee well-sampled detail.

For each output pixel the overlap area divided by the drop area sets the contribution. The program first combines all overlapping pixels of a single exposure. Each exposure then counts at most once in NEXP. For linear flux per pixel the weighted mean is divided by the square of the scale. Integrated aperture flux is directly comparable in a well-sampled region. The same assumption applies to per-pixel rates and inputs with no BUNIT. For surface brightness in explicitly recognised units such as MJy/sr or Jy arcsec-2, the mean stays in the original units. All exposures must then carry the same BUNIT. Convert logarithmic brightness, temperatures or flux per beam to supported linear units before use. Check `ACFACTOR` in the primary header and `drizzle.quantity` and `drizzle.flux_factor` in the JSON record. The factor should be 1 for a solid-angle density. Masked edges and spatially varying coverage can change aperture sums. Neighbouring pixel errors can be correlated. See the [DrizzlePac handbook](https://www.stsci.edu/files/live/sites/www/files/home/scientific-community/software/drizzlepac/_documents/drizzlepac-handbook.pdf) for background on drop size and sampling.

The advanced path also writes HDU 2 (`WEIGHT`), the sum of relative weights after overlap and rejection. It is not a calibrated inverse variance. HDU 1 still counts distinct usable exposures. The retained set, per-frame diagnostics and input hashes are in the JSON record. In the native window, open **Process → Stack** and expand **Selection and drizzle** or **Calibration masters** to access the controls. **Clipped mean** exposes its sigma threshold. The stack button checks the retained count after selection and shows an explanation for incompatible settings.

## Limits

Use calibrated, equally exposed frames of the same size, band, units and scale. Known conflicting filters, units or positive exposure times are refused. Missing values produce a warning. A header can be wrong. Check pixel scale yourself for a translation. By default the command assumes calibrated inputs. It does not match backgrounds or infer a photometric scale. Duplicate paths and aliases are refused. Keep only independent exposures in the input folder.

Directories are read in filename order without recursion. `--part` selects a zero-based HDU. `--plane` selects a one-based plane consistently across inputs. Use new uncompressed `.fits`, `.fit` or `.fts` output names. Stacking improves the signal relative to random noise. Interpolation also correlates the noise. Neither result establishes higher angular resolution. For a separate, labelled visual enhancement, use [restore](restore.md).

See [image processing controls](imaging-checks.md) for the calibration checks, measured input noise and flux and coverage tests across four drizzle grids.
