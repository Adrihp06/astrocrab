# Recovery and false alarms

Astrocrab 0.7.0 was tested on planted signals in three held-out backgrounds and a separate set of historical supernovae. The most useful distinctions are between clean and masked detections, measured and calibrated flux, and a missing record versus a catalogue that never answered.

See the [protocol fixed before scoring](science-controls.md), [score tables and input hashes](science-data/) and [reproduction scripts](../scripts/science/). SDSS, ZTF and WISE identify the background images. This experiment measures performance on those three images and synthetic time series. The 95% ranges for recovery resample whole fields and layouts in 10,000 paired draws. With just three fields, interpret them descriptively.

## What survived five exposures?

Of 768 planted stars, [investigate](investigate.md) put 413 on the review list (53.8%, descriptive 95% interval 6.4–79.4%). The backgrounds are disjoint patches presented as separate exposures. Each row gives clean recoveries over injections at the stated nominal signal-to-noise ratio. Masked repetitions are separate from clean reviews.

| Field | 4 | 7 | 12 | 22 | Masked | Extra reviews |
| --- | --- | --- | --- | --- | --- | --- |
| SDSS | 12/64 | 64/64 | 64/64 | 64/64 | 0/256 | 0 |
| ZTF | 2/64 | 64/64 | 64/64 | 64/64 | 0/256 | 2 |
| WISE | 0/64 | 2/64 | 5/64 | 8/64 | 125/256 | 0 |

WISE has extensive invalid pixels. A source may be visible on several frames and still lack clean measurements. Extra reviews on archive backgrounds can include real sky structure. The next table checks the central reference, the specific mover and the stationary detector pattern. The last two columns count positions across all injected series, including unrelated detections.

| Field | Center | Mover | Defect | Ambiguous | Unassessed |
| --- | --- | --- | --- | --- | --- |
| SDSS | 16/16 | 15/16 | 16/16 | 1 | 0 |
| ZTF | 16/16 | 16/16 | 16/16 | 2 | 0 |
| WISE | 1/16 | 13/16 | 16/16 | 4 | 0 |

Independent noise and single-pixel hits produced 0 reviews in 48 series. For a constant Poisson rate and independent series, the one-sided 95% upper limit is 0.062 reviews per five-frame series. All 12 duplicate trials kept the epoch count unchanged. All 12 incomplete-catalogue trials prevented a clean review.

## Diffuse light at the pilot settings

The two thresholds were matched on pilot false alarms. Both stayed fixed for the test. A recovery needs at least 20% of the injected light on newly positive pixels. Large blends can pass this test. The results describe these masks and this definition of recovery.

| Method | Found | Rate | 95% range (%) | Islands / Mpx tested | False / Mpx |
| --- | --- | --- | --- | --- | --- |
| Astrocrab | 263/648 | 40.6% | 24.1–54.0 | 22/9.45 | 2.33 |
| NoiseChisel | 281/648 | 43.4% | 29.2–53.5 | 21/9.45 | 2.22 |

The paired difference in recovery (Astrocrab minus NoiseChisel) was -2.8 percentage points. The 95% interval runs from -7.1 to +1.5 points. False islands use Gaussian nulls with masks, a gradient and approximate neighbor correlation. Sky areas use nominal pixel scales.

| Field | Method | Found | False / Mpx | False / arcmin² | Null area marked |
| --- | --- | --- | --- | --- | --- |
| SDSS | Astrocrab | 94/216 | 1.87 | 0.0429 | 0.41% |
| ZTF | Astrocrab | 118/216 | 2.80 | 0.0099 | 0.67% |
| WISE | Astrocrab | 51/216 | 2.31 | 0.0011 | 0.45% |
| SDSS | NoiseChisel | 104/216 | 3.74 | 0.0858 | 0.08% |
| ZTF | NoiseChisel | 116/216 | 2.18 | 0.0077 | 0.03% |
| WISE | NoiseChisel | 61/216 | 0.66 | 0.0003 | 0.00% |

Light fractions below are medians. Original overlap measures injected light landing on an existing detection. Newly marked light excludes that overlap. Net light also subtracts the change in estimated sky. The first three fractions include failures and flux lost in holes. Shared counts recovered objects assigned to the same dominant island as another recovery.

| Method | Original overlap | Newly marked | Net, all | Net, found | Shared |
| --- | --- | --- | --- | --- | --- |
| Astrocrab | 0.0% | 0.4% | 0.2% | 63.1% | 8/263 |
| NoiseChisel | 2.4% | 8.3% | 11.1% | 65.2% | 22/281 |

### Recovery by shape and peak

| Profile | Method | 0.20 σ | 0.45 σ | 0.85 σ |
| --- | --- | --- | --- | --- |
| Galaxy | Astrocrab | 1/72 | 18/72 | 40/72 |
| Galaxy | NoiseChisel | 3/72 | 6/72 | 43/72 |
| Halo | Astrocrab | 12/72 | 46/72 | 66/72 |
| Halo | NoiseChisel | 13/72 | 46/72 | 68/72 |
| Stream | Astrocrab | 2/72 | 23/72 | 55/72 |
| Stream | NoiseChisel | 6/72 | 34/72 | 62/72 |

### Recovery by scale

The sizes give disk scale lengths, halo radii and transverse stream widths. The angular range spans the three image scales.

| Profile | Pixels | Arcsec | Astrocrab | NoiseChisel |
| --- | --- | --- | --- | --- |
| Galaxy | 4 | 1.58–11.00 | 7/72 | 7/72 |
| Galaxy | 8 | 3.17–22.00 | 20/72 | 21/72 |
| Galaxy | 13 | 5.15–35.75 | 32/72 | 24/72 |
| Halo | 8 | 3.17–22.00 | 28/72 | 34/72 |
| Halo | 14 | 5.54–38.50 | 45/72 | 45/72 |
| Halo | 22 | 8.71–60.50 | 51/72 | 48/72 |
| Stream | 1.5 | 0.59–4.12 | 14/72 | 23/72 |
| Stream | 3 | 1.19–8.25 | 29/72 | 33/72 |
| Stream | 5 | 1.98–13.75 | 37/72 | 46/72 |

### Time and memory on one thread

Each entry covers 32 interleaved command runs on one logical CPU. Timings include input and output. Both produce the detection map. Stages, sky outputs and file sizes differ. Median CPU time, resident memory and output size accompany elapsed times. System load ranged from 21.8 to 31.8. The p95 is sensitive to competing work.

| Field | Method | Median ms | p95 ms | CPU ms | Peak MiB | Output KiB |
| --- | --- | --- | --- | --- | --- | --- |
| SDSS | Astrocrab | 104.5 | 126.8 | 88.4 | 25.9 | 866 |
| SDSS | NoiseChisel | 1061.5 | 1239.6 | 912.0 | 41.7 | 810 |
| ZTF | Astrocrab | 81.3 | 96.6 | 78.1 | 25.9 | 897 |
| ZTF | NoiseChisel | 856.4 | 936.1 | 830.0 | 40.5 | 810 |
| WISE | Astrocrab | 75.1 | 93.1 | 71.2 | 25.8 | 843 |
| WISE | NoiseChisel | 812.1 | 927.2 | 798.1 | 40.6 | 810 |

## Position checks

The reference stars move from 2016.0 to the simulated observation date. The planted header offset is up to three pixels in each coordinate. A failing header can still have an accurate measured correction. Error is the distance from the planted vector. Cross-validation uses held-out pairs after association. All columns after the counts use pixels.

| Field | Offset fitted | Four folds | Median error | Max error | Median fold p95 |
| --- | --- | --- | --- | --- | --- |
| SDSS | 8/8 | 8/8 | 0.00050 | 0.00203 | 0.0081 |
| ZTF | 8/8 | 8/8 | 0.00065 | 0.00147 | 0.0082 |
| WISE | 1/8 | 0/8 | 0.00128 | 0.00128 | — |

A missing solution is an inconclusive position check. Only one WISE layout supported a shift. The small errors for successful associations cannot be used as a general astrometric precision.

## Differential photometry

The simulated star dimmed to 75% of baseline during two of ten exposures. The model varies transparency and width. It adds four reference stars, including one deliberately unstable star. Each archive frame uses a different background patch. This stresses crowded or clipped measurements. A real time series usually has more common structure across frames.

| Background | Flux | Ratio | Masked | Flagged detection | Stability unchecked |
| --- | --- | --- | --- | --- | --- |
| Gaussian | 240/240 | 240/240 | 0 | 0 | 0 |
| SDSS | 80/80 | 20/80 | 0 | 0 | 20 |
| ZTF | 80/80 | 0/80 | 0 | 16 | 0 |
| WISE | 3/80 | 0/80 | 77 | 74 | 0 |

Flags overlap. All 24 Gaussian layouts excluded the variable comparison. The ratios on the SDSS background carry the stability warning. With no common, verifiable set, some frames retain only the aperture flux. All 403 finite weight comparisons against Photutils agreed within 0.0001 flux units using the same sky. The clipped aperture and clipped sky checks passed in each layout and background mode.

### Flux and uncertainty

Bias and scatter below use measured minus injected flux in aperture units. The reference integrates the exact circle. Scatter is 1.4826 times the median absolute deviation. Coverage counts use the reported error for each usable measurement. A background-only error can miss contamination or source noise.

| Background | Bias | Scatter | Within 1 σ | Within 2 σ |
| --- | --- | --- | --- | --- |
| Gaussian | +0.7968 | 9.0837 | 162/240 | 226/240 |
| SDSS | +2.9078 | 8.0598 | 50/80 | 75/80 |
| ZTF | -2.0031 | 9.8206 | 47/80 | 69/80 |
| WISE | -13.8250 | 0.8498 | 0/3 | 3/3 |

### Depth of the dip

| Background | Usable | Bias from 0.75 | Scatter | Within 1 σ | Within 2 σ |
| --- | --- | --- | --- | --- | --- |
| Gaussian | 48/48 | +0.0011 | 0.0086 | 33/48 | 42/48 |
| SDSS | 4/16 | +0.0065 | 0.0055 | 2/4 | 4/4 |
| ZTF | 0/16 | — | — | — | — |
| WISE | 0/16 | — | — | — | — |

## Subtraction and varying star widths

Each pair has 121 stars and one of four width gradients. A planted 600-unit point source is recovered only with one candidate within two pixels. Counts include degraded subtractions. The global fit is the default. The optional spatial fit must pass its validation gates or keep the global model.

| Field | Fit | Found | Rejected | Warned | Fallback | Calibrated |
| --- | --- | --- | --- | --- | --- | --- |
| SDSS | global | 8/8 | 0 | 12 | — | 4 |
| SDSS | trial | 8/8 | 0 | 16 | 10 | 4 |
| ZTF | global | 8/8 | 0 | 12 | — | 4 |
| ZTF | trial | 8/8 | 0 | 16 | 12 | 4 |
| WISE | global | 8/8 | 0 | 16 | — | 4 |
| WISE | trial | 8/8 | 0 | 16 | 6 | 4 |

Counts after the recovery column refer to all 16 comparisons in each row. The next table gives flux errors for recoveries, other residuals in the injected pairs and both signs in pairs without a planted source. Different background patches can leave unmatched light. Residuals here include genuine image differences.

| Field | Fit | Median error | Max absolute | Others | No injection + | No injection − |
| --- | --- | --- | --- | --- | --- | --- |
| SDSS | global | +64.2 | 172.2 | 60 | 17 | 43 |
| SDSS | trial | +58.5 | 172.2 | 62 | 19 | 43 |
| ZTF | global | +51.8 | 144.1 | 45 | 18 | 27 |
| ZTF | trial | +49.2 | 144.1 | 45 | 18 | 27 |
| WISE | global | +55.4 | 171.3 | 4 | 4 | 0 |
| WISE | trial | +53.2 | 127.4 | 4 | 4 | 0 |

The trial selected a spatial kernel in 20/48 comparisons. In those pairs, the median stellar validation residual fell from 8.2% to 5.5%. Selection depends on this residual. Only 0/20 of the selected pairs passed the separate calibration checks. Smaller residuals alone cannot validate a flux or detection limit.

## How much does catalogue coverage matter?

We scored the production host ranker on 2,203 additional supernovae. The reference center is inferred from historical offsets. Agreement tests a position. It cannot confirm which galaxy physically hosted an event. Each row gives a count, percentage and 95% Wilson interval. The available subset requires a compatible center in the supplied cones.

| Subset | Agreement, all | If available | Among sure |
| --- | --- | --- | --- |
| All | 1843/2203 · 83.7% (82.1–85.1) | 1843/1882 · 97.9% (97.2–98.5) | 1755/1878 · 93.5% (92.2–94.5) |
| B brighter than 16 | 1448/1554 · 93.2% (91.8–94.3) | 1448/1471 · 98.4% (97.7–99.0) | 1401/1492 · 93.9% (92.6–95.0) |
| B of 16 or fainter | 118/131 · 90.1% (83.8–94.1) | 118/123 · 95.9% (90.8–98.3) | 106/116 · 91.4% (84.9–95.3) |
| No B magnitude | 277/518 · 53.5% (49.2–57.7) | 277/288 · 96.2% (93.3–97.9) | 248/270 · 91.9% (88.0–94.6) |
| Crowded | 174/196 · 88.8% (83.6–92.5) | 174/189 · 92.1% (87.3–95.1) | 140/154 · 90.9% (85.3–94.5) |
| Less crowded | 1669/2007 · 83.2% (81.5–84.7) | 1669/1693 · 98.6% (97.9–99.0) | 1615/1724 · 93.7% (92.4–94.7) |

In the two-catalogue trial 1853 shortlists contained a compatible center. 180 shortlists had multiple possibilities. In 33 cases the preferred galaxy had competing alternatives. None of those was marked `sure`. Brightness and crowding are separate partitions.

| Trial | Available | Answered | Unanswered | Agree | Sure / all |
| --- | --- | --- | --- | --- | --- |
| PGC and SGA | 1882 | 1989 | 214 | 1843 | 1878/2203 · 85.2% (83.7–86.7) |
| SGA outage | 1833 | 1939 | 264 | 1788 | 0/2203 · 0.0% (0.0–0.2) |
| Compatible centers hidden | 0 | 329 | 1874 | 0 | 191/2203 · 8.7% (7.6–9.9) |
| Total outage | 0 | 0 | 2203 | 0 | 0/2203 · 0.0% (0.0–0.2) |

**Silent omissions remain a risk.** Removing every compatible center without signalling an outage still produced 191 strong assignments among 329 answers. The flag describes the geometry of the available alternatives. Check catalogue depth, image structure and independent sources before assigning a host.

## Reproduction notes

All three first-choice test images were available. The analysis used the frozen settings throughout. An offline repetition reproduced all scientific scores. After the test we corrected the handling of signed sexagesimal arguments, invalid plane numbers in selections and overlap of the desktop scrollbar. We also clarified terminal counts, including the number of comparison stars retained per group. The original source hashes and a reversible patch are included. The small downloadable observing exercises are separate teaching examples. They were excluded from scoring. The catalogue study uses local data and does not measure live service uptime.
