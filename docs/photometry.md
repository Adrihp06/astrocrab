# Measure a light curve

Start with individual calibrated images of the same field. Check the WCS, sky, saturation, filter and times with [doctor](doctor.md). Choose isolated stars in the same part of the detector as the target and inspect every aperture at the worst seeing. Work on one passband at a time.

```sh
astrocrab photometry night/ --sky 150.10569809 2.19317052 --radius 4 --csv curve.csv --report measurements.json
astrocrab photometry night/ --selection star.selection.json --references stars.csv --json
```

The position can come from an [exported desktop selection](series.md). Include the original image, HDU and plane in the series for checksum and coordinate verification. Otherwise give `--sky RA DEC`. The two angles can be in degrees or sexagesimal, with hours for sexagesimal RA. Add `--motion 2016 45 -120` for a moving star whose input position is at Julian year 2016.0. See [position propagation](epochs.md) for units and assumptions. For cubes use `--part` from zero and `--plane` from one. The same slice is used throughout the series.

## Reading the result

For a quick check at the same sky coordinate in several bands, use [forced photometry in the viewer](view.md#local-depth-and-evidence). It uses the header calibration when available. Use this light-curve workflow for differential photometry with comparison stars.

- There is one forced measurement per readable image, including a signed flux at positions where source extraction found nothing. Inspect `points[].target.aperture`, the flags and `frames` before using any magnitudes.
- Times are in UTC, in chronological order with unknown times last. Frame numbers retain input order. The JSON includes skipped inputs, exposure provenance and each comparison. Adjacent copies of the same exposure cannot supply independent evidence.
- A zero point for the integrated flux gives `aperture_mag = zero_point − 2.5 log10(flux)` for positive flux only. Check the recorded keyword. `--zero-point` overrides it for the whole series. Convert a per-second calibration to the right units first. No aperture correction, extinction, colour term or barycentric time correction is applied.
- With comparison stars, read `relative_flux` for a curve normalized to the group median. A value of 0.75 means 25% below that median. Inspect `ratio` and `differential_mag` to see the unnormalized ratio to the summed comparison light and its magnitude difference.
- The CSV leaves unavailable quantities empty. Exit 2 means at least one input was skipped, excluded or missing a requested measurement or uncertainty. Warnings can still be present on exit 0. Files must be new.

## Picking an ensemble

Repeat `--comparison RA DEC` for a few positions or supply a local `--references` catalogue with `ra,dec,name` and optional motion columns. Use up to 512 stars. A group has the same instrument label, filter and pixel unit. Missing metadata can join dissimilar images. Split such inputs yourself. A missing filter suppresses ratios unless you declare the band with `--assume-band`.

The terminal reports how many of the supplied comparison stars each set retained. For example, `Set 1 retained 0 of 2 comparison stars.` means this group has no reliable denominator. Raw target flux can still be available. In the JSON report, `groups[].used_comparisons` lists the retained indices starting at one. `comparison_screen` gives the reasons for exclusion.

A comparison must be clean with S/N at least 10 in every eligible exposure. Overlapping apertures, masked centres and flagged neighbours can exclude it. The comparison set is fixed within the group. With three or more usable stars and five or more eligible exposures, Astrocrab subtracts the common median change in log flux and screens each star against its formal fractional error with a 0.5% floor. A robust scatter above four error units or two excursions above six rejects the star. Check `groups[].comparison_screen`. For smaller samples look for `comparison_stability_unchecked`. An explicit single reference remains possible. An ensemble never silently collapses to a single star. With at least five eligible samples and at least three requested references, the stability screen needs three common stars before rejection. If the set fails these checks, `ensemble_not_verifiable` leaves the raw measurements available without a differential ratio.

## Apertures and errors

A radius of 1–100 pixels is supported. Each measurement holds the WCS position fixed. The circular boundary is sampled on an 8 × 8 grid in each perimeter pixel. A clipped aperture, saturation or a nonfinite contributing pixel suppresses flux. For radius r the sky annulus begins at max(1.6r, r+2) pixels and ends at max(2.6r, inner+4). Finite unsaturated pixel centres are clipped up to three times at 3.5 robust standard deviations from the median. At least 24 pixels and 45% of the nominal area are required. The flags distinguish a clipped annulus, crowding and insufficient sky.

Let w denote the per-pixel aperture fractions, A their sum, N the sky sample count and s the sky MAD times 1.4826. The variance estimate is s² times [sum(w²) + πA²/(2N)], plus max(flux,0)/gain when a positive gain is known. Without it, `background_error_only` warns that source shot noise is absent. Pixel independence and a locally constant sky are assumptions. Resampling and structured galaxy light can make the errors optimistic. The ratio propagates independent measurement errors, excluding covariance, ensemble selection, calibration and median normalization errors. For low S/N use signed flux and uncertainty. Compare empty apertures and known constant stars on your own data.

For independent checks, [Photutils aperture photometry](https://photutils.readthedocs.io/en/stable/user_guide/aperture.html) supports subpixel masks. Convert FITS coordinates to zero-based array coordinates by subtracting one on each axis.
