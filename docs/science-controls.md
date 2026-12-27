# Observing controls for 0.7.0

This is the scoring protocol set before opening the test images and running the new host sample. The corresponding source and input lists are pinned in `docs/science-data/frozen.sha256`. This is a local freeze, without a third-party timestamp or external adjudication. Keep the first results even if they are disappointing. List transport, parser or harness corrections explicitly. A later algorithm tuned using these results needs a new sample.

## Images and independence

Use `scripts/science/fields.py`. It fixes a pilot field and a different test exposure for each instrument. In the test group, keep the first available file in each ordered list. Switch only on download failure, never on a measured property, and record the URL and checksums. The selection rule is independent of every reported score. The pilot used SDSS 756-2-0427, ZTF 20210207370637 field 421 and WISE 02659r140. The test starts with SDSS 756-2-0440, ZTF 20180325251921 field 314 and WISE 02659r121. These are three backgrounds from different instruments. Some are from the same run as the pilots.

Use the central 896 × 896 cutouts, including holes, sources and background structure. Centers, WCS, dates, detector motion, comparison stars and photometry units in the simulations are deliberately synthetic. The celestial projection crosses RA zero. Pixel scales of 0.396, 1.01 and 2.75 arcsec are nominal. No archive object is classified or announced as new. Each file digest and task name select a separate reproducible random stream. No pixels or scientific labels go to an online classifier.

The images come from the [SDSS DR17 archive](https://www.sdss4.org/dr17/), [ZTF science products at IRSA](https://irsa.ipac.caltech.edu/docs/program_interface/ztf_api.html) and the [WISE archive](https://irsa.ipac.caltech.edu/Missions/wise.html). The source manifests identify the exact observations. Keep downloaded images outside the repository.

## Repeated sources

Run `repeats.py test` with 16 layouts per instrument. Each series has five known dithers with different non-overlapping patches from the field, all presented as separate exposures. This controls the location of injected objects and varies the background. It does not duplicate real pointing errors or the same background in repeated exposures.

* Place four point sources at each nominal isolated signal-to-noise ratio of 4, 7, 12 and 22 per layout. Include one bright reference, a mover at six pixels per exposure, a fixed detector defect and nine single-pixel hits per frame. Match a review entry within two original pixels. Report masked repetitions separately. Check the motion and sensor positions specifically.
* Repeat with independent Gaussian noise and single-pixel hits only. Count all review entries in these null series. On the archive backdrops list any extra entries separately, since ordinary sources and chance alignments can survive there.
* For the first four layouts of each instrument append a duplicate and supply a saved response with an essential service missing. The duplicate must contribute no extra epoch and incomplete coverage must prevent a clean review decision. Keep unassessed and ambiguous positions in the counts.

## Position, brightness and subtraction

Run `calibrate.py test` with eight layouts per instrument.

* Place 135 stars at J2016.0 with random motions up to 450 mas/yr on each axis. Propagate them independently using [Astropy space motion](https://docs.astropy.org/en/stable/coordinates/apply_space_motion.html). Offset the FITS reference point by up to three pixels in each direction. Measure the error in the recovered vector in pixels and the four-fold residuals. Record absent fits. These are errors after association.
* For each layout generate two ten-exposure light curves, one on Gaussian noise and one on disjoint archive patches. The target falls to 75% for exposures four and five. Vary transparency and width. Of four comparisons one alternates between its baseline and 165%. It must be excluded in the Gaussian control. Count all missing and qualified measurements.
* Use a 4.5-pixel radius. Independently recompute the 8 × 8 weights with [Photutils](https://photutils.readthedocs.io/en/stable/user_guide/aperture.html) and require agreement within 0.0001 flux units with the same sky estimate. For bias, scatter and one- and two-sigma coverage compare with the exact geometric circle on the injected profile. Evaluate the normalized dip as well. A clipped aperture must lack a flux and a clipped sky annulus must carry a flag.
* Compare 121 matched stars with width gradients 0, 0.20, 0.36 and 0.48 on different cutouts. Replace holes and deviations above 3.5 sigma in these backgrounds only. Try the global kernel and `--spatial-psf` with and without a fixed 600-unit transient. Require a unique detection within two pixels for recovery. Count rejections, warnings, global fallbacks, other residuals and flux errors. A pair without an injected transient can still contain unmatched sky structure.

## Diffuse light and nulls

Run `diffuse.py test` on four layouts and four null fields per instrument. Each layout adds 54 randomly rotated, separated profiles without avoiding existing sources. Use three peaks (0.20, 0.45, 0.85 times the image noise) and three sizes for each shape. Exponential disks have axis ratio 0.65 and scale lengths 4, 8, 13 pixels. Rings peak at 8, 14, 22 pixels. Curved streams have transverse sigma 1.5, 3, 5 pixels. Each profile is truncated to a 97 × 97 box.

Run Astrocrab `deep --threshold 3.875` and Gnuastro 0.23 `astnoisechisel --rawoutput --snquant=0.99` with the packaged configuration. Apply the same eight-connected 12-pixel minimum for positive islands. A source is recovered if newly positive pixels contain at least 20% of its injected flux, using the original map to exclude pre-existing positives. The denominator includes flux lost in holes. Report cases sharing the same dominant island, original overlap and the net recovered fraction after subtracting the change in estimated sky. This measures segmentation loss, without fitting a total galaxy flux.

Nulls use Gaussian noise with a gradient, the field mask and an approximation to its measured lag-one correlation. Divide the number of positive components by finite input area. Show pixel coverage and results by survey. On the pilot, three layouts and six nulls per instrument gave 210/486 recovered and 2.47 false islands per input megapixel at 3.875, versus 215/486 and 2.61 at 0.99. We chose the nearest pilot false-alarm rate from a grid of six Astrocrab cuts. Freeze both regardless of how far apart the test rates turn out. [NoiseChisel](https://www.gnu.org/software/gnuastro/manual/gnuastro.pdf) permits field-specific configuration. This comparison covers one workflow.

For timing, use `timing.py test --blocks 16`. Pin both processes to one logical CPU and one thread. Use two warm-up blocks followed by 16 interleaved blocks alternating ABBA and BAAB. Include input, processing and output. Use NoiseChisel's tile-sized sky output for timing and check every detection map against the full-size variant. Record wall time, process CPU, peak RSS, load and output size. The two programs have different processing stages. Report per-field medians and p95, without extrapolating to other instruments or hardware.

## Host association

Use the published [Asiago fields](https://vizier.cfa.harvard.edu/ftp/cats/B/sn/ReadMe), [PGC](https://vizier.cfa.harvard.edu/ftp/cats/vii/237/ReadMe) and [SGA 2020](https://www.legacysurvey.org/sga/sga2020/). Use `hosts.py` with the unchanged production ranker via `examples/host_trial.rs`. The ranker receives positions, shapes and catalogue availability only. The scorer sees the supernova identifier and reference position.

* Use confirmed entries with named hosts, years from 1996, both positional offsets available with known directions and a separation of at least 3 arcsec. Infer the nucleus from the offsets. Exclude both previous lists in `docs/hosts`, their normalized host identifiers and positions within 20 arcsec of earlier centers or saved coordinates. Retain one per remaining normalized host in catalogue order. Perturb each query by 0.5 arcsec standard deviation per coordinate with an event-specific seed.
* Agreement means a center within the larger of 6 arcsec and 12% of the listed offset. It measures positional consistency with historical information. Older coordinates, galaxy blends and aliases can affect this proxy. Count it both over all cases and where an agreeing galaxy was supplied. Keep the unanswered cases and state the denominator of every conditional rate.
* Break out integrated B magnitude 16 or fainter, brighter, and missing or other bands. A crowded field contains two input centers within 60 arcsec of the query separated by more than 10 arcsec. Count geometric alternatives and competing entries separately.
* Take both 90-arcmin cones, then remove SGA with a reported outage, withhold every compatible center without signalling an outage, and finally report a total outage. Missing large catalogues or overlapping alternatives must never produce a `sure` assignment. A reported total outage must produce no assignment. The withheld case measures the risk of confident wrong answers under silent incompleteness.

## Interpreting rates

Give counts and denominators first. Use Wilson intervals (95%) for host proportions. For repeated-source and diffuse completeness use a paired hierarchical bootstrap of fields and whole layouts within each field, 10,000 draws and seed 73017. For zero events report the one-sided 95% upper rate under an explicit Poisson model. Show the variation by field. Three background images cannot characterize a population of surveys. Repeated layouts share their backgrounds and matching noise, and the intervals are descriptive. No timing cut or minimum performance is asserted by unit tests. If a correctness guard fails, investigate and record any rerun separately.
