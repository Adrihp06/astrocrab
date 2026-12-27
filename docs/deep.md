# Find diffuse light in a FITS image

Use `deep` on a calibrated, linear image. It looks for connected patches of light or deficits at several widths. The first question is whether a feature survives a change of background scale. A second exposure can then show whether it follows the sky.

```sh
astrocrab deep field.fits --report light.json --map mask.fits --csv light.csv --ds9 bounds.reg
astrocrab view field.fits --deep light.json --offline
astrocrab view field.fits --deep light.json --offline --no-open -o light.html
```

Orange marks positive regions and cyan marks negative ones. Click a coloured pixel for its region number, signed score, area, flux and warnings. Zoom in to inspect holes and edges. In Marks, turn off Diffuse light to inspect the original pixels. A coarse display cell can include both signs and appear purple. The inspector always looks up the original pixel. Point detections and catalogue matches are separate. A catalogue query at one point cannot identify an entire patch.

Use the same zero-based `--part` and one-based `--plane` for analysis and viewing. The viewer checks the SHA-256 of the entire FITS file, dimensions, part, plane, coordinate ranges, areas and overlaps. A 64 MiB limit applies to imported reports. The viewer trusts the supplied measurements after these consistency checks. It does not open paths named inside the report. The HTML embeds the measurements and picture. Review them before sharing.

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
