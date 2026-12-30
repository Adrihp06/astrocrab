# Find diffuse light in a FITS image

Use `deep` on a calibrated, linear image. It looks for connected patches of light or deficits at several widths. The first question is whether a feature survives a change of background scale. A second exposure can then show whether it follows the sky.

```sh
astrocrab deep field.fits --report light.json --map mask.fits --csv light.csv --ds9 bounds.reg
astrocrab view field.fits --deep light.json --offline
astrocrab view field.fits --deep light.json --offline --no-open -o light.html
```

Orange marks positive regions and cyan marks negative ones. Click a coloured pixel for its region number, signed score, area, flux and warnings. Zoom in to inspect holes and edges. In Marks, turn off Diffuse light to inspect the original pixels. A coarse display cell can include both signs and appear purple. The inspector always looks up the original pixel. Point detections and catalogue matches are separate. A catalogue query at one point cannot identify an entire patch.

Use the same zero-based `--part` and one-based `--plane` for analysis and viewing. The viewer checks the SHA-256 of the entire FITS file, dimensions, part, plane, coordinate ranges, areas and overlaps. A 64 MiB limit applies to imported reports. The viewer trusts the supplied measurements after these consistency checks. It does not open paths named inside the report. The HTML embeds the measurements and picture. Review them before sharing.

## Limit growth on noisy backgrounds

Use `astrocrab deep field.fits --conservative --map strict.fits` alongside the usual map. The starting absolute score rises from 3.875 to 4.5 unless you set `--threshold`. If a core peaks less than one score unit above the chosen threshold, growth stops after at most four steps and requires an absolute score of at least 2.5. Stricter `--grow` and `--grow-to` limits still apply. Stronger cores use the ordinary growth settings. Both signs follow the same rules.

In two blocks of 16 simulated blank backgrounds based on four overlapping WISE W2 frames, the default marked 38 and 49 positive regions. The conservative mode marked three in each block. This costs sensitivity. Of 864 profiles added to real images per block, 126 and 136 passed the recovery check with the option, versus 217 and 244 by default. A recovery required newly marked pixels to cover at least 20% of the added signal. A missing patch in the stricter map is inconclusive.

## Try the example

Open the [interactive example](../examples/view/diffuse.html) or download [diffuse.fits](../examples/diffuse.fits) to reproduce it. This synthetic image has a known sky of 100 units. Use the automatic background on your own field unless you have an independent estimate.

```sh
astrocrab deep diffuse.fits --sky-level 100 --scales 9,17,33 --zero-point 24 --map mask.fits --report layer.json --ds9 bounds.reg
astrocrab view diffuse.fits --deep layer.json --offline
```

Look for one positive region near FITS (78, 66) and one negative region near (190, 173). Check the mask warning on the positive region. The [five-frame exercise](night.html) illustrates an independent check for a point source. See [field tests](science-validation.md) for recovery, flux missed and false alarms by area.

## Recheck the background

```sh
astrocrab deep field.fits --mask defects.fits --scales 9,17,33,65 --mesh-size 256 --report coarse.json
astrocrab deep field.fits --threshold 4.5 --grow 0 --report cores.json
```

Use a nonzero mask for bad pixels, halos of foreground stars or scattered light. The first plane of the first image in the mask must have the same dimensions. Astrocrab checks the two WCS solutions on a 3 × 3 grid to 0.05 pixel when both are available. With a missing solution it warns and assumes pixel alignment. No resampling takes place. Inspect the mask yourself, especially for distortion between check points.

Use `--sky-level` only for an externally measured background in the same units. It fixes the level and disables the per-width offset subtraction. Noise is still estimated from the image. Large structures can raise the fitted sky or the scatter. Small mesh cells can subtract the object itself. Try a coarser mesh and an independent exposure before reporting a faint halo.

## How a region is made

1. Estimate the local median and 1.4826 times the median absolute deviation (MAD) on a stratified grid with three rounds of 3-sigma clipping. The default mesh is twice the widest box or 64 pixels, whichever is larger. Empty cells use medians of the successful cells. Bilinear interpolation joins their centres. At least one cell needs 48 usable samples and measurable noise.
2. Exclude non-finite pixels, user masks and saturation. Mask isolated excursions of either sign at `--clip` (5.5 local noise units) and enlarge their mask and the saturation mask by `--grow-mask` (3 pixels per side). The same rules apply to both signs.
3. At each valid pixel sum the standardized samples in each square and divide by the square root of the useful count. At least 65% of the full square must be usable. The default widths are 9, 17, 33 and 65 pixels when three widths fit across the short axis. Supply up to 16 odd widths between 5 and 511, at most half the shorter dimension. The image must be at least 32 × 32.
4. Subtract the median box score unless using a fixed sky. Estimate the scatter by scaled MAD. With at least 1,024 samples a second width from (P30 − P10)/0.75715 can reduce the estimate by at most 20% if bright wings raise the MAD. The applied scale is at least one. A usable width needs at least 64 samples with nonzero scatter. `filters` records the actual offsets, widths and scales.
5. Keep the largest absolute adjusted score per pixel with its sign. Require 12 eight-connected centres of one sign at an absolute score of 3.875 by default. Grow accepted cores by at most 24 steps through centres of that sign scoring at least 1.75. `--min-area`, `--threshold`, `--grow` and `--grow-to` control these choices. Equal or higher growth thresholds or zero steps leave just the cores. A footprint can join separate cores. `joined_cores` flags that case. No deblending is assumed.

Overlapping filters, multiple widths and correlated sky structure matter. A score of 4 must not be interpreted as a four-sigma false-alarm probability. Check the negative structures for indications of oversubtraction, background gradients or reduction artefacts. A negative patch can also be astrophysical. The [field controls](science-controls.md) explain the operating point and how to repeat the injections.

## Outputs and limits

| Output | Reading |
| --- | --- |
| `--map` | An 8-bit FITS image. 0 below the cut, 1 positive, 2 negative, 255 masked or untested. The image stores classes, not successive region IDs. |
| `--report` or `--json` | The model grid, masks, scales, coverage, flags, measurements and exact footprints. Each `runs` entry is `[y, first_x, last_x]` in one-based FITS coordinates with both endpoints included. A file report also includes local paths. |
| `--csv` | One row per footprint ordered by absolute peak score. Coordinates are geometric centres and may fall outside a curved region. RMS axes are geometric moments of the footprint. |
| `--ds9` | Image-coordinate bounding boxes labelled with sign and region ID. For an exact mask use the FITS map or the JSON spans. |
| Text | At most 24 rows. Exit 0 means the configured widths were measured. Exit 2 means at least one width was omitted. A failed measurement is an error. |

The flux is the signed sum of the input minus the fitted sky over the retained pixels. It includes sky noise selected by the search. It omits masked samples, faint outskirts and light absorbed by the background model. There is no correction to total flux or derived distance. `core_px` counts high-score pixels in the final footprint and `cores` counts the accepted seed islands. Inspect `edge`, `near_mask`, `sky_extrapolated`, `joined_cores`, `compact` and `check_flux_sign` before interpreting the result.

For a positive region and positive flux, a celestial WCS and a zero point allow a mean surface brightness in magnitudes per square arcsecond. The calculation is `ZP − 2.5 log10(flux / area_arcsec2)`, using the local WCS Jacobian at the centre. `--zero-point` refers to one unit of the integrated image flux. If your calibration is for counts per second and the pixels are counts, adjust for exposure time first. The total tested area uses a single central scale. Inspect projected areas separately in wide, distorted fields.

A single image cannot establish catalogue completeness, the distance of an object or its discovery. For repeated point detections use [investigate](investigate.md). For changes between epochs use [compare](compare.md).

## Test a faint patch across exposures

Unzip the [five-frame practice set](night.html) and work inside `practice/`. Keep all outputs outside the input directory. The supplied frames use an artificial zero point of 25 for this exercise. Substitute a measured photometric zero point for your own data.

```sh
astrocrab deep night/ --multiscale-sky --mesh-size 40 --scales 9,17 \
  --coadd joint.fits --sky-map sky.fits --streams --stream-map ridge.fits \
  --depth-map depth.fits --zero-point 25 --aperture-px 6 \
  --inject 8 --seed 41 --report deep.json
astrocrab view joint.fits --deep deep.json --offline
astrocrab view depth.fits --offline
```

The exercise has five eligible inputs in groups of three and two. It has **zero diffuse detections**. Look for roughly 24.82 mag/arcsec² in six-pixel boxes and five recoveries from eight artificial signals. Open the coverage plane with `--part 1` and the split groups with `--part 2` and `--part 3`. Their common area contains 41,796 pixels. A count of two alone is insufficient if both samples came from one group.

To select explicit files, use `astrocrab deep first.fits --add second.fits --add third.fits --coadd joint.fits --report deep.json`. The first eligible input sets the output grid. Check the WCS against stars with [doctor](doctor.html) first. Use independent linear frames in the same known band, units and dimensions. Each needs a supported celestial WCS, a UTC observation time and a positive exposure duration. Previously combined frames, repeated pixels or exposure IDs, overlapping times and suspected shared noise are excluded. Review `joint.frames` and `joint.skipped`. No automatic check can prove statistical independence.

1. Fit and remove the sky in each frame. `--multiscale-sky` takes the median of distinct grid estimates at the requested spacing, twice that spacing and four times it. Local noise comes from the finest grid. Inspect `sky_scales` for the actual grids and the largest discrepancy. `--sky-level` instead sets the original background for all inputs in their own units.
2. Align by WCS with bilinear interpolation. Keep the centre scale within 1% of the reference. With header zero points, multiply each flux by `10^(0.4 × (reference zero point − input zero point))`. The allowed difference is at most five magnitudes. Without header zero points use equal durations and ensure matching photometric scales yourself. `--zero-point` calibrates the output units only.
3. Alternate frames in time order between two groups. Each frame has one weight, the inverse variance from its median grid noise on the common flux scale. Only pixels with support in both groups enter the combined search. `--coadd` saves the combined linear image, NEXP and the two group images before the optional halo and external masks. Without it `image.sha256` is null and the report cannot be overlaid on another file.
4. Repeat the diffuse search independently in each group on the common footprint. `joint.regions[].split_test` reports `detected_in_both` when the combined peak lies inside a footprint of the same sign in each group and the sums have that sign. `not_repeated` means this check failed. `unavailable` means a group search lacked support. `halo_model_required` calls for independent inspection before removing stellar light. A very faint source may be visible only in the sum.
5. The split check uses the same instrument and a location selected from the combined data. Flat-field errors, repeated reflections and background structure can survive it. Inspect the original frames, a different reduction and another field or instrument before making an astronomical interpretation.

## How deep is this image?

For a compact source, the viewer estimates a [local aperture limit](view.md#local-depth-and-evidence) at its position. A diffuse feature covers a different area and may be affected by sky subtraction over much larger scales. Use the surface brightness checks below for extended light.

```sh
astrocrab deep field.fits --depth-map depth.fits --aperture-px 10 --sky-map sky.fits --report limits.json
```

`--depth-map` needs a supported WCS and a zero point for an integrated flux of one in the input units. Supply `--zero-point` if the header cannot provide it. With 0.4 arcsec per pixel, a ten-pixel box is four arcseconds on a side. Choose the scale of the structure you care about and use the same angular aperture when comparing fields.

The map estimates the scatter of sky-subtracted means of complete non-overlapping square boxes. It uses at least 24 boxes per measurement cell, after masking, with at most 256 along either dimension. A cell spans at least eight box widths or one sky mesh spacing, subject to the field boundary. With scatter `s = 1.4826 × MAD`, the limit is `ZP − 2.5 log10(3s / A)` for local pixel area `A` in square arcseconds. The WCS Jacobian includes shear. The second plane counts the boxes. NaN marks unsupported cells or masked positions. `--sky-map` saves the fitted sky and noise used for the final search. On a coadd these describe the residual background.

A larger limiting magnitude means a fainter measured noise level. This measurement includes pixel correlation within the aperture. Unresolved light and flat-field errors can increase the scatter. The limit cannot establish catalogue completeness or a distance. For a deep-imaging example with an explicit angular aperture, see [Trujillo & Fliri (2016)](https://arxiv.org/abs/1510.04696).

## Model stellar wings

Mark only stars you have identified. Write one-based centres and radii in input pixels in a CSV. For a stack use the reference grid.

```csv
x,y,core,radius
132.4,87.6,7,48
```

```sh
astrocrab deep field.fits --halo-stars stars.csv --halo-model wings.fits --report cleaned.json
```

Compare with an uncorrected run. The inner core is masked. Each one-pixel ring needs 12 finite samples spanning at least five octants, excluding other marked stars' fitting areas. The outer reference needs 24 samples and five octants in the outer 15% of the fitting interval or two pixels, whichever is wider. The model uses a three-ring median, subtracts only a positive excess above that reference and tapers to zero at the outer edge. Unmeasured rings receive no extrapolation. Inspect `halos.stars`, the model map and the `halo_subtracted` flag. Scattered light need not be circular. A galaxy halo or real stream crossing the fit can be attenuated.

## Look for stream segments

```sh
astrocrab deep field.fits --streams --stream-width 5 --stream-map score.fits --report search.json
```

Sixteen directions are tested. Each central strip spans seven widths along its sampling axis. The side strips have the same width, with a one-width gap on either side. Each cross section needs at least two thirds of the samples in all three strips and a segment needs three quarters of its cross sections. For each direction the signed contrast is centred on its empirical median and divided by at least one robust scatter unit. `--stream-width` accepts odd values from 3 to 63 pixels. Choose a width matching the projected feature and repeat at another width.

`streams.segments` gives peak coordinates, endpoints of the trial strip, the angle counterclockwise from the image x axis and the signed score. The threshold is the larger of 5.25 and `--threshold`. Neighbouring maxima inside a retained segment are suppressed. At most 10,000 rows are saved. The FITS map keeps signed scores including weaker responses. The footprint CSV and DS9 boxes still describe the separate diffuse search. Inspect dust, aircraft trails, ripples around bright stars and the control strips themselves. A local ridge can be part of a curved feature. A high score alone cannot identify a stellar stream.

## Check recovery

```sh
astrocrab deep field.fits --inject 24 --seed 42 --report recovery.json
```

The command adds synthetic circular Gaussians to a separate copy of the field and repeats the background fit, clipping, search and segmentation. Peak intensities cycle through 0.25, 0.5, 0.85 and 1.25 local sky sigma. Profiles end at three Gaussian sigma. Requested and placed counts can differ on crowded images. A recovery needs the injected centre in a positive footprint with its peak within two Gaussian sigma. Each trial region can count once. `injections.trial` records the positions and outcomes. No artificial source enters the science image, base regions or map.

These trials select empty, usable centres after any coaddition and stellar model. They test diffuse detection under those conditions. They do not measure losses in earlier processing, the stream detector or crowded fields. The separate end-to-end controls inject into individual exposures and include blank fields.

### What the split check costs

In 24 held-out synthetic fields, using four exposures recovered 173 of 216 injected patches, up from 94 with the first exposure alone. The extra sensitivity also gave 19 positive regions on blank fields, up from 7. Requiring `detected_in_both` retained 120 of the 216 patches, one blank region of either sign and none of the 24 patches present in a single exposure. Both viewers show the split result when you inspect a region on the saved coadd. Use the sum to find weak features and the split test to prioritise follow-up. See the [joint search controls](deep-controls.md) for the selection rule, stream tests, blank area and timing.
