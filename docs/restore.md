# Inspect fine detail

`astrocrab restore` makes a separate FITS file with a filtered display in HDU 0 and the unfiltered input values in HDU 1. Check the original before interpreting any feature. A sharper edge can come from the filter itself.

## Preview a region

On the desktop, open a FITS image, zoom into the object and choose **Process → Detail**. Choose **Unsharp mask** or **Richardson-Lucy**, adjust the width in input pixels and click **Preview centre**. Toggle **Show preview** to compare the same patch with the input. Pan to another region and request a new preview to inspect it. Changing a filter parameter clears the old preview. **Save full frame** creates a new file. Use **Open result** and the HDU menu to switch between **Filtered** and **Unfiltered** at the same position.

A preview only changes the display. Pixel readings, source marks and measurements refer to the open input. The preview includes a margin around the patch. Very large margins are refused. Reduce the width or iteration limit if the preview exceeds six million working pixels.

## Start with a mask

Try this on `field.fits` produced by the [five-exposure stack](stack.md).

```sh
astrocrab restore field.fits --method unsharp --fwhm 3 --amount 0.6 -o visible.fits
astrocrab view visible.fits --offline
astrocrab view visible.fits --part 1 --offline
```

The mask subtracts a Gaussian-smoothed copy, shrinks the residual towards zero by the noise threshold and adds a fraction of what remains to the input. Start with a small **Amount** and inspect star cores and empty sky as well as the object. If a dark border appears, reduce the amount. An unsharp mask can create negative values.

## Estimate a width from the field

```sh
astrocrab restore field.fits --method rl --fwhm auto --iterations 4 -o inspect.fits --json
```

Select **Measure stellar PSF** in the desktop detail panel for the same estimate. The program measures half-height crossings along both detector axes for isolated peaks at least twelve noise sigmas above the local sky. It discards saturated, blended, truncated and strongly elongated profiles, then uses a robust median of at least three consistent widths. Check `estimated_psf.stars`, `fwhm_px` and `scatter_px`. The measured width sets a circular Gaussian approximation. It does not fit non-Gaussian wings or spatial variation. A single planet cannot calibrate the stellar PSF. Use an independently measured width if the fit fails.

## Try a measured blur

For [Richardson–Lucy deconvolution](https://scikit-image.org/docs/stable/auto_examples/filters/plot_deconvolution.html), estimate the full width at half maximum (FWHM) from isolated unsaturated stars in the same image. Use the same filter and focus. A planetary disk or a resolved moon is a poor proxy for a point source. The example uses an illustrative three-pixel Gaussian.

```sh
astrocrab restore field.fits --method rl --fwhm 3 --iterations 4 --json -o detail.fits
astrocrab view detail.fits --offline --center 105,105 --zoom 4
```

Each iteration compares the observed positive signal with a blurred prediction and propagates the damped residual back through the same Gaussian. The algorithm accounts for finite support along the edges and by missing samples. It preserves samples at or below the sky pedestal. It can stop early if all residuals are within the noise threshold. A single symmetric Gaussian cannot reproduce a changing or asymmetric instrumental response. Excessive iterations, saturation or a wrong width can produce bright rings, dark halos and convincing false structure.

## Controls

| Option | Meaning |
| --- | --- |
| `--fwhm` | Required width, 0.5 to 64 input pixels. The Gaussian radius is twice this width rounded up. |
| `--amount` | Mask strength from 0 to 3, default 0.75. For RL, blend from the original (0) to the iteration result (1, default). |
| `--iterations` | RL only, from 1 to 50. Default 6. Start low. |
| `--noise` | Non-negative noise sigma in image units. The automatic estimate uses neighbouring pixel differences. After interpolation, measure a representative blank patch yourself. |
| `--damping` | Soft threshold in units of noise sigma, 0 to 10. Default 2. Zero noise or zero damping disables protection. |
| `--background` | RL sky level. The default uses a sampled median. Set it explicitly if the target fills most of the image. |
| `--region X,Y,W,H` | Return only this rectangle, starting at its one-based lower-left FITS pixel. The operation reads the plane and uses neighbouring pixels beyond the requested rectangle. |
| `--part`, `--plane` | Zero-based HDU and one-based plane. The default is the first suitable image, plane 1. |

## Keep the evidence

The primary HDU is labelled `DISPLAY`. HDU 1 is labelled `ORIGINAL` and contains the corresponding pre-filter values converted to float32 physical units. Keep the original file for its full precision and header. Invalid input samples stay invalid. A cropped output records its origin in `ACX0` and `ACY0` and adjusts a supported WCS. The file records the input SHA-256, method, parameters and warnings. The optional JSON summary includes the output path.

```sh
astrocrab detect detail.fits --part 1
astrocrab view detail.fits --part 1 --offline --no-open -o original.html
```

The viewer labels the filtered plane and suppresses source measurements on it. Use the original exposures for precision work. A candidate visible only after sharpening needs independent evidence. Save outputs under fresh, uncompressed FITS names. All processing is local.
