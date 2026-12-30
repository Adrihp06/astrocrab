# Practice with five frames

Can you find the star missing from a reference list and tell when it faded? This five-minute exercise uses simulated data. The telescope shifts between exposures. There is also a moving source and one single-pixel hit.

[Download night.zip](../examples/night.zip) and extract it. Open a terminal in the extracted `practice` directory. Keep `catalogue.csv` and `comparison.csv` next to the `night` folder. All steps run offline. The coordinates and dates are invented.

## Review the five exposures in one window

With the development desktop build, run `astrocrab view night/ --window --offline --catalogue catalogue.csv`. Press **O** and choose **Scan exposures**. Open **Light curve**, enter `comparison.csv` and choose **Measure**. Click the fourth point to inspect the dimmer source. Press **M** to see the moving object. The [Observatory walkthrough](observatory.html#reproduce-the-practice-run) shows how to compare an earlier exposure, record a decision and save a report.

## 1. Follow the same sky position

```sh
astrocrab view night --offline
```

On the desktop, click the star at FITS `105, 105` in the first frame. Press Ctrl+E (Command+E on macOS) to save `01.selection.json` in your working directory. Then press Page Down. The same position has moved to pixel `112, 101`. Press `B` to blink between the aligned frames. Look for an object that shifts against the stars. Use the [series controls](series.html) to measure separations or save a session.

Close the window to return to the terminal. On a server, save the first exposure as an interactive page and open `first.html` in a browser.

```sh
astrocrab view night/01.fits --catalogue catalogue.csv --offline --no-open -o first.html
```

## 2. Find the missing star

```sh
astrocrab investigate night --catalogue catalogue.csv --review --csv candidates.csv --report evidence.json
```

Open `candidates.csv`. One row should survive, near RA 150°, Dec +2°. Check that `state` is `repeated` and `clean_repeats` is 5. The star follows the sky through all five pointings. Its entry was deliberately left out of `catalogue.csv`.

In `evidence.json`, look at `counts`. The moving source has a separate `motion` entry. The review filter limits the CSV. The report retains the other detections for checking.

## 3. Measure the change

```sh
astrocrab photometry night --sky 150 2 --references comparison.csv --radius 5 --csv curve.csv --report curve.json
```

Look for `Set 1 retained 4 of 4 comparison stars.` Read `relative_flux` in `curve.csv`. The fixed set of comparison stars lets you distinguish a change in the target from an exposure that was brighter for all stars. Your last digits may vary.

| Frame | FITS X, Y | Relative flux | Estimated error |
| --- | --- | --- | --- |
| 01 | 105, 105 | 1.015 | 0.0034 |
| 02 | 112, 101 | 1.000 | 0.0032 |
| 03 | 100, 113 | 1.007 | 0.0037 |
| 04 | 115, 112 | 0.752 | 0.0028 |
| 05 | 97, 96 | 0.754 | 0.0034 |

The last two points recover the planted **25% drop**. The simulation has a deliberately high gain. In observations with real stars, check the [uncertainties and reference-star flags](photometry.html) before interpreting a dip. Five points alone cannot establish its cause.

## Use your click instead of typing coordinates

If you saved a selection on the first frame, run these two commands in the same directory. Check the filename shown by the viewer if you saved more than once.

```sh
astrocrab investigate night --selection 01.selection.json --catalogue catalogue.csv
astrocrab photometry night --selection 01.selection.json --references comparison.csv --radius 5
```

The first command checks just the selected position. Look for five clean measurements. The second follows your chosen point through the exposures. If the viewer snapped to the measured centre, its subpixel position may differ slightly from the planted coordinates. Expect a similar dip. The sky sample and error estimate can differ.

## Try a diffuse source

Open the [interactive footprint example](../examples/view/diffuse.html). Click near `78, 66` on the orange region and `190, 173` on the cyan region. Switch the diffuse layer off to inspect the pixels. These synthetic regions have opposite signs.

To reproduce the example, save [diffuse.fits](../examples/diffuse.fits) alongside the CSVs and run the [diffuse light exercise](deep.html#try-the-example).

Outputs use fresh filenames. If you rerun a command, change its output names or work in a fresh copy of the exercise.
