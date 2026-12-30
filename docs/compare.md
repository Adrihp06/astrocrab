# `compare`: what is different between two images of the same sky?

```sh
astrocrab compare tonight.fits reference.fits --output out/             # two files; products in out/
astrocrab compare tonight.fits --survey legacy --output out/            # reference from a public survey
astrocrab compare tonight.fits reference.fits --stamps 63 --output out/ # also cutouts of every residual
astrocrab compare tonight.fits reference.fits --catalogue objects.csv   # associations, offline
astrocrab compare a.fits b.fits --science-part 1 --science-plane 2 --reference-part 3 --reference-plane 1
astrocrab compare tonight.fits reference.fits --inject-random 20 --seed 3   # what would be found? (simulated)
astrocrab compare tonight.fits reference.fits --json                    # the report, schema astrocrab.compare
```

`compare` subtracts a reference from an image of the same sky and lists what is left, positive and negative, with its
significance. The sign is science minus reference: a positive residual is brighter in the science image. **A residual is a
measurement of the difference, not an object, a transient or a discovery**: it can be a change in a known source, a
subtraction artefact, a defect or noise. Neither the presence nor the absence of a residual is a discovery or its
refutation, and nothing here is a classifier or a score. Both inputs are only read; every output is refused if it is an
input (also through a link), and files of an earlier run are replaced only with `--overwrite`.

## Method

1. **Reading.** Pixels without data (NaN) and, if the header says `SATURATE`, saturated pixels and the cores of saturated
   stars are masked. Stars are found with the detector of `detect`. The band is read from the header (`FILTER`, `BAND`,
   WISE bands). In 0.7.0, `date_keyword` identifies the exact time keyword, including the archive
   aliases `MJD_OBS` and `DATE_OBS`. When the two archive times disagree by more than one second after conversion
   to mid-exposure, the date stays empty and the image notes explain why.
2. **Mapping.** A map from science pixels to reference pixels from the two WCS (TAN, SIP, TPV, SIN), on a grid of nodes
   checked against the exact WCS.
3. **Registration.** The stars of both images are paired from a vote on the offsets between star lists, then a polynomial
   of the offsets in reference pixels is fitted. The order is the lowest that does not need to be raised (a higher order
   must cut the scatter by more than 15%; `--alignment-order` is a limit, not a goal). The WCS offset and the scatter after
   the fit are reported. With fewer than `--min-stars` stars in common the pair is rejected, or, with `--trust-wcs`, used
   with the WCS alone and exit 2.
4. **Resampling** of the reference on the science grid, Lanczos-3; a reference with finer pixels is first blurred; where a
   pixel has no data among its neighbours the data that remain are used only if they are most of the weight, and the pixel is
   flagged (mask bit 64).
5. **PSF matching.** The image with the narrower stars is convolved: a Gaussian first, then a kernel of free pixels fitted by
   least squares on the stars (a quarter of them held out to measure what is left). The reference is convolved unless its
   stars are wider than 1.02 times the science width, in which case the science is, and the difference is then at the
   resolution of the reference.
6. **Scale and background.** One joint fit of a flux scale (linear across the field) and a background polynomial
   (`--background-order`): the background on blank pixels, the scale on bright ones. Changes across the field of either
   are warned about.
7. **Noise.** The variance is propagated from the sky noise of both images, measured on blocks of pixels with a one-sided
   sigma estimator that does not follow galaxies, plus a systematic fraction of the reference light (measured on the held-out
   stars) and photon noise if the gain is known.
8. **Matched filter and calibration.** A Gaussian matched filter gives the significance of a point source at every pixel. It
   is divided by the scatter of the significance over the whole difference if that scatter is above 1 (the noise inflation
   that was measured); a scatter far under 1 is reported as a suspected same exposure (below).
9. **Residuals.** Peaks of the significance at or above `--threshold` of both signs, each measured by a PSF fit (empirical
   PSF from the stars) with flux, error and chi-square. The **negative peaks are the control**: noise and subtraction
   artefacts are symmetric, so about as many negatives as positives are expected from them, and the report counts them and
   gives the number that Gaussian noise alone would make (Rice's formula with the measured gradient of the field). Negative
   residuals are not only noise: a source that faded, moved away or is only in the reference is negative too.
10. **Flags** on each residual: `edge`, `near_masked_pixels`, `partial_overlap`, `near_saturation_in_science`,
    `near_masked_in_reference`, `not_point_like` (chi-square above 2.5), `dipole_pattern` (a neighbour of the opposite
    sign, the signature of a position or PSF error), `on_reference_source` (a source of the reference lies there, so the
    residual is a change on a source, or the subtraction of one).

## Inputs and what is refused or degraded

| Situation | What happens |
|---|---|
| Bands known to differ (filters more than 10% apart in wavelength) | refused, exit 4. `--allow-different-bands` runs it with exit 2: every residual may be a colour term |
| Bands close but different (3 to 10%) | exit 0 with an information warning: a colour term remains |
| Band unknown in one image | warning `band_unverified` (exit 2) |
| `--same-band` | the declaration is recorded and **never hides what the headers say**: if they say the bands differ the status is `declared_against_headers`, with the warning `band_declared_against_headers` and exit 2 |
| Reference covers part of the image | exit 2, `partial_overlap`, with the fraction compared; a survey reference says its covered footprint. Not compared never means nothing there |
| No stars in common, no overlap | rejected (exit 4) with its cause: `registration_failed`, `no_overlap` |
| PSF kernel cannot be fitted | rejected (`kernel_failed`) |
| Survey does not answer or has no data | exit 3 (no answer) or 4 (no coverage); never read as an empty sky |
| Reference much noisier or blurrier than the science image, or taken after it | adequacy `marginal` or `poor`, with the reasons |
| The two images look like the same exposure (the difference has far less noise than two independent images would leave) | warning `same_exposure_suspected` (exit 2), adequacy `poor`, `sensitivity.valid = false`. **A pair of the same exposure validates nothing about sensitivity or depth, and an empty result says nothing about change in time** |
| Too few stars to verify alignment, PSF or scale (`--trust-wcs` with fewer than `--min-stars` stars in common, or fewer than that for the kernel) | warnings `alignment_not_verified` and `calibration_unverified` (exit 2), adequacy at best `marginal`, `sensitivity.valid = false`, `residuals.calibrated = false`, and **every residual is flagged `scale_unverified`** (text, HTML, JSON, `residuals.csv`; also in an injection run, whose report says it is not a validation). The PSF width, the flux scale and so the PSF-fit fluxes and significances can be biased by more than their quoted errors; a residual on a star can be that bias alone. Nothing in the numbers is changed, and thresholds are not lowered: it is not told to be calibrated |
| The scatter of the significance is clearly under 1 but above a copy (below 0.6, above 0.25) | warning `noise_suppressed_possible_correlation` (exit 2), `sensitivity.valid = false`, `depth_verified = false`: the images may share part of their noise (for instance a reference stacked with the science frames), and independence and depth are not verified. The cause is not looked for or named |
| PSF changes across the field | check `psf_varies_across_the_image` and `psf.spatial`. See the optional [spatial fit](#spatial-fit) |

Exit codes: 0 compared; 1 usage or file error; 2 degraded (any warning that is not information, or a clap usage error);
3 incomplete (a catalogue or survey could not be asked); 4 rejected. The text of every warning is in the report.

## Products (`--output DIR`)

* `difference.fits`: extensions `DIFFERENCE` (science minus reference after scale, background and PSF matching, in science
  units, with the WCS of the science image), `SIGMA`, `SIGNIFICANCE`, `MODEL` (the reference as it was subtracted) and
  `MASK` (bits: 1 no data in the science file, 2 saturated, 4 outside the reference, 8 reference pixel without data, 16 lost
  to the border of the convolution, 32 too little of the window has data or inside `--edge`, 64 reference interpolated).
  Valid pixels are those with no bit but 64.
* `residuals.csv`, `report.json` (schema `astrocrab.compare`, version 1), `report.html` (navigable), `residuals.png`
  (montage of the residuals).
* With `--stamps SIZE` (odd, 15 to 255, for instance 63): `stamps/residual_*.fits` and `stamps/manifest.json` (schema
  `astrocrab.compare.stamps`). Each file has `SCIENCE`, `REFERENCE`, `DIFFERENCE`, `SIGMA`, `SIGNIFICANCE`, `MODEL` and `MASK`,
  all SIZE by SIZE, with the WCS of the stamp. The manifest has the unit of every extension, the times of both images, the flux
  ratio and the matched FWHM, the noise inflation, the validity of the pixels of every stamp, the SHA-256 of every file and the
  provenance of both inputs. Read [the cutout contract](stamps.md) to check WCS, signs, masks and calibration with the
  offline Python reader. Keep both the sign and the residual number as the identifier. These measurements contain no
  ZTF alert history, real/bogus score or classification.

## Catalogue coincidences

`--catalogue FILE` (the JSON of `region --json` or `annotate --report`, or a CSV with `ra,dec`) and `--online` (one question
to the public services, once, when there are residuals) associate a residual with objects within `--match-radius` (or the
published extent of a galaxy). The association is an attribution to be checked: it does not explain the residual and **does
not remove it**; a residual over a galaxy stays a residual. A service that does not answer is told and gives exit 3, never an
empty sky.

## Validation by injection

`--inject X,Y,FLUX` and `--inject-random N --seed S --inject-snr MIN,MAX` add fake stars to the science pixels in memory (the
files are not touched; every product of the run says it is simulated) and run everything twice, with and without them. The
report gives completeness by signal-to-noise bin, the recovered over injected flux, the pull (error over quoted error),
the position offset and the spurious residuals (not injected and not in the baseline). The result is the same for the same
seed whatever `--threads`.

## Measurements

See "Phase 5" in `community-plan.md` for the measured completeness and contamination, the accuracy of injected fluxes, the
real pairs, the timings and the comparison with Gnuastro. Scripts: `scripts/compare_examples.py` (a small repeatable set
with `EXPECTED.md`), `scripts/compare_validate.py`, `scripts/compare_benchmark.py`, `scripts/compare_gnuastro.py`.

## Limits

* The significance rests on the sky noise measured in blocks and on one calibration over the whole difference. Near bright
  sources the real noise is larger; that is why residuals over a reference source are flagged and a systematic fraction of its
  light is added. **The significance is not a probability of being real.**
* With `--trust-wcs` and few stars the alignment, the PSF width (it was 3.9 px against 4.6 to 4.9 px in a Legacy Survey cutout with 4 stars), the flux scale (kernel sum 0.92 for a true 1.00) and the fluxes that follow (an injected source recovered 27% low, 21 times its quoted error) are biased, and the quoted errors do not include that bias. The program flags and warns; it does not correct it. Get more stars, a wider field, or do not trust the numbers of such a run. `--inject` on such a pair is not a validation either.
* A scatter of the significance under about 0.6 means the noise of the difference is less than two independent images would leave. Shared noise is one possible cause, and then the flux limit is not a depth. A scatter that is only slightly under 1 is not warned about: noise that is only partly shared can still hide there.
* The default kernel is global. Even after a successful spatial fit, each exposure has a single width for point-source detection and flux estimation. Inspect residuals across the field.
* The alignment is a polynomial of the star offsets (a shift to a quadratic map); distortions beyond that are not modelled.
* Colour terms and photometric calibration are not corrected: scale and background are fitted, not calibrated.
* A survey reference is one request around the middle of the image: where the footprint is larger, only that part is compared.
* A reference that is wider than the science PSF limits the difference to its resolution; a noisier one limits its depth.
* Under-sampled images (stars under 1.8 pixels wide) leave residuals at sub-pixel shifts.
* Pixels without data inside stars are filled only to fit the kernel; they remain masked in the difference.
* The test data are simulated (Gaussian stars, white noise) and a pair of real WISE exposures; there is no claim on other
  instruments, crowded fields or extended nebulosity.

### Few control stars, shared noise and shared exposures

Two limits matter before you believe a flux, a significance or a depth.

- **Few common stars, or an alignment that was not verified.** With `--trust-wcs` the WCS is used as given. If too few stars are common
  to both images to check the alignment, the fluxes of the residuals, their significance and the depth of the comparison are **not
  calibrated**, whatever the output prints. Treat such a run as a look, not a measurement. Check the `registration:` line (stars in
  common, stars used, scatter after the fit) before reading anything else.
- **Shared noise or a shared exposure.** If the two images share noise, or the reference was built with the science exposure among
  its inputs (a stack that includes tonight's frame), the comparison cannot validate its depth or the independence of the two sides, even
  when the two FITS files are not identical. The same-exposure warning detects identical files, not this. Ask where the reference came from.

## Spatial fit

```sh
astrocrab compare tonight.fits reference.fits --spatial-psf --json > difference.json
```

This optional trial models smooth changes in the stellar profile. It first fits the usual global kernel. It also needs a verified alignment, at least 32 fit stars, at least eight in each quadrant and at least 12 additional matched stars. Every fourth star in brightness order goes to the latter set. A diagonal penalty of 1% of the mean normal-matrix diagonal stabilizes each local fit. A usable quadrant retains at least six stars. Its kernel must have a sum between 70 and 130% of the global sum, a centroid shift of at most 1.5 pixels and a ratio of absolute weight to flux scale of at most three. The four accepted kernels are normalized to the global sum and interpolated bilinearly between quadrant centres. Outside the centres the nearest edge value applies.

Alternate reserved stars select the model. For at least six such stamps, the median residual RMS divided by local signal RMS must improve by more than 10% and the 90th percentile must increase by at most 10%. The local 90th percentile must also stay at or below 0.15 and the worst normalized residual at or below 0.25. The local sky offset is estimated just outside the evaluation disk. The other reserved stars supply the systematic error estimate when the local fit wins. If the trial fails, the original global path reuses its whole validation set. A systematic fraction above 0.10 together with significance scatter above 2 flags unverified calibration and depth. Scatter above 3 suffices on its own. These stars still share the registration, input pixels and sky model. Independent images remain essential for validation.

Read `psf.spatial.selected` and `reason` in JSON. A failed trial retains the global kernel and records `spatial_psf_fallback`. The fitted kernel cannot calibrate bad registration, colour terms or different instrument responses. The comparison catalogue uses the science image date for [stellar motions](epochs.md).

### Registration radius

The offset histogram uses one-pixel bins anchored at zero and evaluates the 3 × 3 support around observed offsets. Equal support favours the bin with the most direct pairs and then the smallest correction to the WCS. In a development control a fractional search radius of 11.88 pixels put the first tied bin almost two pixels from the correct offset, outside a 1.5 pixel matching gate. The regression test now checks the same stars at four search radii. The subsequent mutual matching and fit still have to pass.

## Sky coordinates in output images

Select each HDU from zero and each plane from one. The third FITS axis varies first.
The JSON records the selected HDU and plane of each local file. A comparison of slices from
one file without distinct observation times cannot establish a temporal change.

Differences and all stamp extensions now carry the science WCS, including its CD or PC
matrix. Stamp reference pixels include the crop offset, even where an edge has been padded.
Older products could lose the linear matrix. Regenerate those files from the original observations
before using sky coordinates. A local linear transform in an extension takes precedence over
one in the primary HDU. Celestial units must be degrees, following the
[FITS standard, section 8](https://fits.gsfc.nasa.gov/standard40/fits_standard40aa-le.pdf#page=37).
Explicit non-degree units or a coupling to a higher axis preclude a two-dimensional sky solution.
