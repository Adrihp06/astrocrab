# Read the evidence for a residual

Use the local reader to hand measured cutouts to an analysis notebook. It checks the files before producing a JSON index. Reading the data does not require an account, a network connection or a classifier.

## Reproduce the example

In a checkout with the CLI on PATH, install Astropy and NumPy in your own analysis environment. These are dependencies of the example reader. The Rust CLI can write the files on its own.

```sh
astrocrab compare site/examples/compare/science.fits \
  site/examples/compare/reference.fits --stamps 63 --output pair
python3 scripts/read-stamps.py pair \
  --science site/examples/compare/science.fits \
  --reference site/examples/compare/reference.fits
```

The two inputs are synthetic. Expect `positive, 1` and `negative, 1` in the index. The first flux is about +15,098 counts and the second is about −156 counts. The two signs are numbered independently. Match on both fields. `simulated_injection` records whether `compare` itself added sources. A value of `false` does not establish that the camera took the exposures.

The paths after `--science` and `--reference` let the reader verify the originals against recorded SHA-256 values. If an original is unavailable, omit its argument and retain `original_checked=false`. No image path inside a report is followed. The index still contains sky positions, times, instrument metadata and filenames for the stamps. Review those before sharing any output.

## Contract

Keep `report.json` next to the `stamps` directory. The report uses `astrocrab.compare` version 1. The directory contains `astrocrab.compare.stamps` version 1 in `manifest.json` and a FITS file per selected residual. Use only the files listed there. `--stamps-max` can leave listed residuals without stamps, and `--max-residuals` can limit the list itself. An empty set can also reflect insufficient coverage.

Each stamp has seven square planes with the WCS of the same region of the science image. Coordinates in the report and the cutout are FITS coordinates with centre (1, 1) at the first pixel. In a NumPy array that pixel is `[0, 0]`. For either axis, subtract the first parent pixel listed in the manifest and add one to obtain the stamp coordinate.

| Plane | Interpretation |
| --- | --- |
| SCIENCE | Original science grid. Includes injected signal in injection runs. |
| REFERENCE | Reference resampled onto the science grid, in its own units, before scaling or PSF matching. |
| DIFFERENCE | Science minus reference after the matching performed by `compare`. Positive means brighter in the science exposure. |
| SIGMA | Propagated per-pixel uncertainty in the units of the difference. |
| SIGNIFICANCE | Matched-filter response with the measured noise inflation. This is a separate calculation from dividing the preceding planes. |
| MODEL | Reference model used in subtraction, in science units. Check `CONVOLVD` to see which image was blurred. |
| MASK | Unsigned byte. Use an entry for the difference only if `(bits & 191) == 0`. |

Bit 64 marks bilinear interpolation and is informational. Bit 128 marks padding outside the science frame. A finite value in a source image can lie under an invalid difference pixel. Keep missing samples masked. Never fill them with zeros for a downstream measurement.

```python
from astropy.io import fits
import numpy as np

with fits.open("pair/stamps/residual_0001_neg.fits") as cutout:
    valid = (cutout["MASK"].data & 191) == 0
    difference = np.ma.array(cutout["DIFFERENCE"].data, mask=~valid)
    print(difference.count(), difference.size)
```

This example uses 3,717 of 3,969 pixels. The stamp centre can also be unusable. Check `centre_usable` before measuring there.

## What the index establishes

The reference reader checks both JSON versions, signed identities, metadata, digests, dimensions, units, plane order, pixel validity, differences in sign convention and the position in the cropped WCS to 0.02 pixel. It accepts regular, uncompressed stamps up to 4 MiB each, manifests up to 32 MiB and reports up to 64 MiB. On failure it returns exit code 1 without a partial index. An invalid command line returns 2.

Its `astrocrab.stamp_index` version 1 includes the manifest digest, producer, dates and input identities, mask rule, scale and PSF, both peak counts, missing stamp count and the list of measurements. Keep the warning codes and residual flags. `CALVER` in new FITS products and `calibration_verified` in the index describe the internal scale and PSF checks. `sensitivity_valid` reports the separate depth check. Neither establishes the physical nature of a source.

A consumer trained on survey alerts would also need the survey's own calibrated photometry and errors, observation history, quality cuts, passbands, contextual features and the exact preprocessing used for that instrument. A 63 × 63 cutout alone cannot supply those quantities. This format carries no ZTF alert, real/bogus probability or supernova label. Before using another instrument, validate any proposed model with independent nights, blank fields, known events and injection tests through the whole reduction pipeline.

To exercise the reader, including deliberately mismatched data and an injected source, run `python3 scripts/check-stamps.py target/release/astrocrab --scratch "$HOME/.cache"`. It writes into an isolated temporary directory and compares both original hashes afterwards.
