Open a FITS file, put the stars on the sky and inspect the catalogue entries near each detection. The native [desktop viewer](desktop.html) can do this in one run. You can also keep each step as a [command](cli.html).

[Explore a saved field in your browser](../examples/view/field.html) · [Download the practice exposures and three catalogues](../examples/field.zip)

The saved field works offline. A new measurement needs the **desktop build** from [Install](install.html).

## Start with your image

```sh
astrocrab view image.fits
```

Open **Field** with **G**. If the viewer opened the image in regions, check the memory estimate and click **Load full plane**. This option works for [planes of up to 64 million pixels](large-images.html). The next step depends on the header and the references you have.

| Starting point | Action |
|---|---|
| A plausible WCS and a network connection | Click **Query whole field**. Automatic mode checks the solution when suitable reference stars are available. |
| A star list | Drop the CSV or saved catalogue on Field. Add more lists for matching. Click **Solve locally** or **Analyse locally**. |
| One or more overlapping FITS exposures with a reliable WCS | Drop the first on Field. Use **+ FITS** for additional references, up to eight. Choose the HDU and plane. Add a catalogue for a separate check. |
| No WCS, approximate pointing | Select **Search near a sky position**. Check centre and radius, then **Solve and query**. |
| No WCS or pointing | Select **Search local sky indexes** and choose an [Astrometry.net index folder](solve.html#find-a-field-with-local-indexes). |
| Just the image with a WCS | **Measure locally** lists the detections. You can query the field or a single point later. |

**Automatic** prefers a selected reference or a suitable local star list. A WCS can look plausible and still be displaced. When the check finds a clear disagreement, a new fit must succeed before the viewer will use it. If the check is inconclusive, inspect the warning. A header can remain unverified. **Use header coordinates** explicitly skips the check.

A header pointing is a starting guess. Review RA and Dec in degrees. The cone radius is in arcseconds and should cover the furthest corner plus the expected pointing error, up to 7200 arcseconds. The viewer can suggest values from unambiguous pointing and scale metadata. A missing scale makes the default radius a guess. An inaccurate centre or too few common stars can prevent a solution.

**Query whole field** sends the sky region to the configured catalogues once for the frame. **Include VizieR and VO cone services** extends that search to many more tables and servers. Leave it off for a quick check. A query near a position reuses the retrieved records after fitting. Pixels remain on your computer. Opening a file, panning and selecting a source work locally. Start with `--offline` to disable network queries.

Provide a separate star catalogue to check the header or a solution derived from FITS, indexes or another catalogue. Give each list a reliable source name. **Astrometry** checks it against the resulting sky coordinates. A conflict leaves the candidates and their separations available for inspection but withholds the significance of the associations. A missing check or poor overlap leaves the absolute pointing unverified. Read [how the check works](field.html#check-the-plate-against-catalogues).

## Try a field without sky coordinates

Unzip [field.zip](../examples/field.zip) and work inside the `field` folder. These exposures, catalogue names and magnitudes are synthetic. The target crosses zero right ascension. The second exposure has a different scale, pointing, orientation and handedness.

```sh
astrocrab view target.fits --analyse --offline \
  --catalogue atlas.csv --catalogue infrared.csv --catalogue blue.csv
```

1. **Astrometry** shows the fitted scale and the scatter on stars excluded from the fit. In this example 40 check stars give about 0.08 arcsec RMS. The outline shows the area supported by the fit. A position beyond it is an extrapolation.
2. **Objects** lists 169 detections. Select `d12` by name or click near pixel (867, 66). Expand **Record** for each nearby entry. The three magnitudes are for the r, J and B bands. They are catalogue measurements, independent of the flux just measured in this exposure.
3. Look at `d127`. The two possible positions remain separate. The example has 162 matched detections, one ambiguous and six without a match in the supplied lists. A match can include several records.
4. **Coverage** describes which files and services contributed rows. Each practice CSV declares the cone used to select its records.
5. Click [Discover](field.html#discover). The five review candidates start with d23. Use **Next** to centre d72. Inspect d163 under **Objects** to see why it was held outside the area checked by stars. An HTML export lets you inspect the same decisions with **Discover** and **Held**.
6. **Save evidence** writes the selected result. Use [Tools](view-actions.html) → **Export** → **Interactive HTML** with **Include field evidence** to share a reviewable copy. Check file names, paths, catalogue terms and image permissions before sharing.

To transfer the coordinates from an exposure, try

```sh
astrocrab view target.fits --reference reference.fits --catalogue atlas.csv --offline
```

The practice set also includes two partial exposures. Each on its own covers too little of the target for a reliable fit. Try them together.

```sh
astrocrab view target.fits --reference left.fits --reference right.fits \
  --catalogue atlas.csv --offline
```

Astrocrab combines the reference positions, counting a shared star once. The result uses 123 stars for fitting and 40 for checking. A further comparison with the atlas finds 163 associations. In **Astrometry**, open **Reference images** to see how each file contributed. Use the reference selector to choose which exposure to inspect.

**Blink reference** alternates the aligned views. **Compare…** opens the subtraction controls. A different PSF or band can leave residuals. Inspect the warnings before interpreting the difference. **Original** reopens the input and keeps the reports.

For a deliberately misplaced header, run `astrocrab view offset.fits --analyse --catalogue atlas.csv --offline`. Inspect the header check and compare the old positions with the new ones. The pixel grid is unchanged.

## Inspect the real sky

In the [saved field](../examples/view/field.html), search for `d6` or click near (50, 35). The image is a 256 × 256 cutout of the COSMOS field from Legacy Surveys DR10, r band. Detections are local. Catalogue data come from an earlier saved search. The NED record COSMOS 1622959 lies about 0.15 arcsec from the measured position. The catalogue reports a redshift of 0.913. Neither the name nor that redshift was measured from the image.

A previous annotation search was saved with 11 service entries. Nine supplied usable answers. SIMBAD and the primary Gaia service did not answer. The separate Gaia route through VizieR did. The saved field has 56 matched detections, eight ambiguous and eight with no nearby record. Coverage can change with catalogue versions, filters, search depth, time and availability.

In the native window, **Query point (Q)** requests a fresh identification for the selected position. Use **More catalogues** in the inspector for an extended search. The saved browser page only shows stored evidence. It never submits a request.

Image credit — [Legacy Surveys / D. Lang (Perimeter Institute)](https://www.legacysurvey.org/acknowledgment/), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Astrocrab applies a display stretch and overlays the measured positions.

## Keep a point answer

With an object selected, press **Q** to ask about its position. The inspector distinguishes the position you clicked from the measured centre. Expand **Details** under each record to see the available values. A star with a known proper motion and epoch may have two positions. One is the catalogue entry, the other is the position used for the match. The band, brightness and redshift belong to their individual catalogue records.

**Save answer** keeps the full identification as JSON. **HTML** and **Markdown** write reports for reading. These files can contain local paths. Review them before sharing. **Save evidence** in Field keeps a smaller selection with its measurements, matches and coverage.

To return later, open the exact FITS used for the query. If the run fitted a new plate, this is `solved.fits`. In **Field**, choose **Setup** if you are looking at results, then **Open saved**. Drop `field.json` in the field slot and the saved answer in the point slot. Either report also works alone. Click **Open locally**. A point answer selects the matching detection or marks the verified position. Press **G** to return to the whole field.

The equivalent terminal commands work from the directory containing the files.

```sh
astrocrab view solved.fits --field-report field.json --identify solved.answer.json --offline
astrocrab view solved.fits --field-report field.json --identify solved.answer.json \
  --offline --no-open -o annotated.html
```

For a transient, [host](host.html) can review the galaxy coverage of the saved answer locally. A nearby galaxy alone cannot establish a physical association.

## Check the same position in another image

With a candidate selected, choose **Check other exposures** and drop a FITS with a WCS into **Compare**. Inspect the reference peak and the aperture separately. A negative flux is possible. **Shallow** means that the local background can hide a source this bright. Follow the [two-night exercise](view.html#reproduce-a-two-night-example) for a calibrated example with 169 detections.

## Keep the evidence

Each run uses a new folder. Look for `analysis.json` (inputs, commands and warnings), `field.json` (measurements, coverage and records) and `pairs.csv` (the long table). A new plate solution also writes `solved.fits` and `solution.json`. A header check writes `verification.json`. Some workflows reuse a saved cone and reference stars. Cancelling leaves the displayed input intact.

The same steps in the CLI let you inspect each intermediate result. Use unused output paths.

```sh
astrocrab solve target.fits --catalogue atlas.csv --offline \
  --output solved.fits --report solution.json
astrocrab field solved.fits --solution solution.json --offline \
  --catalogue atlas.csv --catalogue infrared.csv --catalogue blue.csv \
  --report field.json --csv pairs.csv
astrocrab view solved.fits --field-report field.json --offline
astrocrab view solved.fits --field-report field.json --no-open -o review.html
```

Reopen the image used for matching, including any newly written sky coordinates. The viewer checks the file hash, HDU, plane, measurements and associations before showing the overlay. Avoid changing a list, report or image mid-run.

A small residual measures agreement with the chosen reference. A shared bias, poor fit near the detector edge or an unmodelled proper motion can still shift the sky position. Read [plate fitting](solve.html), [catalogue matching](field.html) and [the image checks](doctor.html) for the numerical limits.
