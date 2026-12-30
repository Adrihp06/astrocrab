# Cutout

Compare a detection in a FITS image with the same patch of sky in a public survey.

```sh
astrocrab cutout ztf.fits 175.9574139 -0.0264322 --size 120 -o check.png
```

This example uses ZTF exposure 149837063, field 421, CCD 16, quadrant 4, r band. Both panels are 120 arcseconds across.
The default is 60, the range 5 to 600. Give RA and Dec in degrees or as hours and degrees with colons.
For a list, keep the JSON lines that [unknown](unknown.md) writes.

```sh
astrocrab detect ztf.fits > detections.csv
astrocrab unknown detections.csv --image ztf.fits --observatory I41 --json > unknown.jsonl
astrocrab cutout ztf.fits --list unknown.jsonl --limit 10 -o checks
```

Use the observatory code of the image. Only `nobody_has_it` and `could_not_be_known` get pictures, in input order,
named by row number. The terminal keeps the distinction. The default limit is 20. Use `--list -` to read standard input.
Existing PNGs with the same names are replaced. Use `--no-survey` for the local panel alone, without network access.

## Reading the picture

North is up, east left. The green marks surround the position. Each side has its own contrast. **Red stripes mean missing
data.** A hole at the centre gets a warning, even when the rest of the survey is present. A position outside the local image
is an error before any request. In a list the command reports that row and continues. It uses the first image part
whose sky coordinates contain the point and the first plane there. It does not join adjacent chips.
Choose an explicit HDU with `--part` (from zero) and a cube plane with `--plane` (from one, axis 3 varying fastest).
For example, to extract the third plane of HDU 1 without a survey request, run

```sh
astrocrab cutout cube.fits 170 20 --part 1 --plane 3 --threads 2 --no-survey -o slice.png
```

The thread count applies to FITS decoding and defaults to one.

The survey may have data, lack coverage, or fail. A failure is reported even if a fallback works. Exit 3 means at least
one comparison was unresolved because a service failed. Confirmed lack of coverage exits 0, as does a successful comparison.
Exit 1 indicates an input, processing or output error. A gap or a masked pixel cannot tell us whether the telescope ever
pointed there. The viewer sometimes returns HTTP 500 outside its footprint. Only an independent empty list of overlapping
tiles lets us treat such a response as no coverage. A malformed image or tile list is a failure.

The grid is tangent to the sky at the requested position. Every sixteenth display point is mapped through the full
inverse FITS coordinates (TAN, SIP or TPV). Between them the coordinates are interpolated. Only the required rectangle of
pixels is requested from crabfits. The left panel takes the nearest original value, with at least two samples per pixel
at the centre, so a one-pixel cosmic ray stays sharp. If that would take over 2400 samples across, ask for a smaller field.
The survey can be averaged when finer than the display. This is for inspection. Measure fluxes on the original data.
Motion between epochs, poor astrometry, blends, saturation and different filters can all change the comparison.
Missing pixels follow the FITS masks and non-finite values. Constant local regions are treated as blank. Blocks of zeros
at least 3 by 3 in fractional floating-point data are assumed to be padding. Zeros in integer counts can be real.

## Sources and reuse

Checked 2026-12-25. The Legacy viewer and CDS hips2fits returned FITS images. The STScI filename service answered,
but direct PS1 FITS cutouts returned “FITS file not found” in the trial. The order below is the fallback order.
The nearest available broad band is tried first, defaulting to r for unknown filters. Other viewer bands may fill gaps.
Requests contain numeric position and field geometry plus fixed service parameters including the chosen survey and band.
No header strings, paths, observing dates, source labels or pixels are uploaded. Each request uses the normal network
client, with a 40 second timeout and an 8 MB limit. Use `-v` for the trace.

- [Legacy Surveys DR10](https://www.legacysurvey.org/dr10/description/) and [DECaPS DR2](https://www.legacysurvey.org/viewer/?layer=decaps2)
  use the [viewer](https://www.legacysurvey.org/viewer/). Its [image terms](https://www.legacysurvey.org/acknowledgment/)
  specify [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) and visible credit “Legacy Surveys / D. Lang (Perimeter Institute)”.
  Keep the credit, link the source and licence online, and indicate the crop, reprojection and contrast changes.
- [Pan-STARRS DR1](https://outerspace.stsci.edu/spaces/PANSTARRS/overview) is the second choice, before DECaPS.
  Observations by the PS1 Science Consortium, archived at STScI. The [CDS HiPS properties](https://alasky.cds.unistra.fr/Pan-STARRS/DR1/r/properties)
  credit CNRS/Université de Strasbourg for the HiPS database under [ODbL 1.0](https://opendatacommons.org/licenses/odbl/1-0/).
  That database licence does not grant separate rights to the underlying observations. Follow the archive acknowledgments for publications.

The years on the right describe the survey, not an individual exposure. Stacks can include many nights.

## Checks on public images, 2026-12-25

The right side in each case was the live DR10 r image. Positions in degrees, widths in arcseconds.
The SDSS image exchanges the axes, PTF turns them nearly 180 degrees, and ZTF has north toward decreasing y.

| Image | Centre | Width | Gaia DR3 sources | Median / largest separation in PNG pixels | Largest in input pixels |
|---|---|---:|---:|---:|---:|
| SDSS run 756, camcol 2, frame 427, r, TAN | 179.6997774 −0.4836064 | 90 | 3 | 0.59 / 1.58 | 0.75 |
| PTF 201004082462, field 2643 CCD 1, R, SIP | 175.5073933 −0.1091360 | 120 | 4 | 0.52 / 0.91 | 0.23 |
| ZTF 20210207370637, field 421 CCD 16 q4, r, TPV | 175.9574139 −0.0264322 | 120 | 9 | 0.77 / 1.39 | 0.35 |

These are measured light centres in the rendered PNG, including the effects of different seeing, sampling and motion.
Use [Gaia DR3](https://vizier.cfa.harvard.edu/viz-bin/VizieR?-source=I/355/gaiadr3) within 80 arcseconds of each centre,
G ≤ 20.5, within 218 display pixels of centre on both axes. With 480 points across, take the centroid within 3.8 arcseconds
of each catalogue position, using only grey pixels, weighted by the excess above 120 of 255. No shift fitted and no
motion correction. The central sources were 3602838264052166400, 3795729407139409152 and 3795639345969642624.
The largest offset, SDSS source 3602838264052165248, is 0.30 arcseconds. Its catalogued motion alone is about
0.28 arcseconds over 17 years. Three of the 16 separations exceed one enlarged display pixel.
A separate offline test compares the interpolated coordinates directly with the FITS projection to 0.01 input pixel.

### Time

Median elapsed milliseconds for nine whole processes after one warm-up, release build, Debian Gnuastro 0.23.
Each cell gives Astrocrab / Gnuastro. Both were restricted with `taskset` to 1 or 8 CPUs and Gnuastro also got
`--numthreads=1` or `8`. The cutout takes one thread at either limit.

| Same centres as above | Crop, 1 | Crop, 8 | Align, 1 | Align, 8 |
|---|---:|---:|---:|---:|
| SDSS | 2.12 / 16.92 | 2.41 / 17.25 | 14.32 / 145.27 | 14.76 / 82.31 |
| PTF | 1.54 / 16.88 | 2.35 / 17.78 | 14.41 / 215.62 | 15.17 / 131.83 |
| ZTF | 1.90 / 16.86 | 2.25 / 17.38 | 14.39 / 213.40 | 13.71 / 134.67 |

- Crop alone uses the existing crabfits `dump` example (`image.region` to native doubles) versus `astcrop --mode=img --section`
  to FITS. The squares are 151 pixels centred at (1399,231), 59 at (395,411) and 59 at (810,934), FITS counting.
  All values were compared for equality.
- Align uses `cutout --no-survey` including the PNG versus `astwarp --gridfile` writing FITS. Both cover 60 arcseconds
  on a 480 × 480 tangent grid, CRPIX (240.5,240.5), 0.125 arcseconds per pixel. The sampling differs intentionally.
  Gnuastro integrates pixel areas. The cutout preserves native peaks. Network time is excluded.
- WCSLIB rejected the original PTF header with both SIP and PV terms. For timing only, both programs got the same
  copy with the redundant PV cards removed. The position checks used the original.
