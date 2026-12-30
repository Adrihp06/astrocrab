# Detect

`astrocrab detect image.fits` finds the sources of an image and measures them. It uses no network and opens no database.

```console
$ astrocrab detect image.fits > sources.csv
```

It reads `.fits`, `.fits.fz` and `.fits.gz`. The table goes to the standard output, and what was found out about the image to the standard error.

**It is made for compact sources: stars and small galaxies**, which are what Astrocrab can look up. It does not look for faint and extended
light, such as the halo of a galaxy: that is what NoiseChisel, of [Gnuastro](https://www.gnu.org/software/gnuastro/), is for.

## Faint stars and close pairs

Run `astrocrab detect image.fits --sensitive --json` for a second pass. This uses a threshold of 4.65. Give `--sensitive --threshold 5` to test the extra pair search at the usual threshold. An explicit threshold always takes precedence.

For an elongated island with one surviving maximum, the extra check compares a single Gaussian template with two overlapping templates. It requires support for both centres and a dip on the less smoothed image. It skips very bright, large or crowded islands and widths outside 1–4 pixels in Gaussian sigma. Check the `blended` flag and inspect the original pixels. A lower threshold admits more noise peaks, and an extended object can resemble a pair.

In 20 simulated 768 × 768 fields with Gaussian stars and white noise, the optional mode recovered 1,097 of 2,000 isolated stars at ideal signal-to-noise 5 and both components of 401 of 800 pairs at 1.25 FWHM. The default recovered 793 stars and 273 pairs. Matching was one to one within two pixels. Four blank fields gave one detection with the option and zero by default. These examples were used during development. Performance depends on the field and the PSF.

## Options

| | |
|---|---|
| `--sensitive` | search for faint stars and close pairs |
| `--threshold 5` | least signal to noise of a source, from 2 to 1000 |
| `--min-size 3` | fewest connected pixels, once filtered |
| `--fwhm PIXELS` | width of the stars at half height. It is measured; give it if the image has few stars |
| `--threads N` | all there are by default. The result is the same, byte by byte, with any number |
| `--part N` | part (HDU) of the file, the first one being 0. By default, the first with an image, and it says which. Of a cube, the first plane |
| `--json` | one JSON object per line |
| `--verbose` | the time of each step |

## What it writes

A header line and one source per line, by rows of the image. With `--json`, the same names; what is not known is `null`, and `flags` is a list.

| Column | |
|---|---|
| `ra`, `dec` | degrees. Empty if the header does not give a position that can be trusted |
| `name` | `d1`, `d2`... |
| `error_arcsec`, `error_pixels` | position error, 1 sigma in each axis. It leaves out that of the solution of the image (WCS), which nobody wrote in it |
| `x`, `y` | pixels; the centre of the first one is (1, 1), as in FITS |
| `flux`, `flux_error` | in the units of the image, without the sky |
| `mag`, `mag_error` | only if the header has a zero point in a form that is known: `MAGZP` (ZTF), `MAGZERO`, `FPA.ZP` with `EXPTIME` (Pan-STARRS) or nanomaggies (SDSS) |
| `snr` | signal to noise of the detection against the sky: what `--threshold` cuts |
| `fwhm_pixels`, `ellipticity`, `angle` | size and shape of a Gaussian like the source, as seen, with the blur of the image. The angle goes from the x axis to the y axis |
| `flags` | words separated by spaces |

Two of the lines of an SDSS image:

```csv
ra,dec,name,error_arcsec,x,y,error_pixels,flux,flux_error,mag,mag_error,snr,fwhm_pixels,ellipticity,angle,flags
175.6328647,-0.0175461,d2,0.0731,1819.347,4.899,0.185,1.258508,0.1925,22.2504,0.1661,6.373,2.98,0.619,-84.4,
175.6329386,-0.1955077,d3,0.0232,200.943,5.682,0.0586,12.12809,0.7485,19.7905,0.0670,35.57,3.47,0.078,-75.9,edge extended
```

A source with a flag is not removed. What each one says:

| Flag | |
|---|---|
| `edge` | so close to the border that part of its light is out |
| `saturated` | a pixel over `SATURATE`, or a flat top |
| `bad_pixels` | pixels without data in it |
| `cosmic_ray` | sharper than the stars of the image |
| `trail` | long and thin, or on something that is |
| `blended` | it touches another one. Both were measured without the light of the other |
| `extended` | clearly wider than a star. Its flux is the sum in an ellipse, and not that of a star |

Errors include the noise of the light of the source only if the header has the gain (`EGAIN`, `GAIN` or `CELL.GAIN`) and the pixels are counts; if not, it
says so. The stacks of Pan-STARRS keep hyperbolic arcsines (`BSOFTEN`): they are turned into counts first. Areas filled with a
single value count as without data.

The first and last rows or columns of a detector often have a level of their own, and would come out as a row of sources. If one of the 5 nearest to a border is off the sky next to it by more than 0.3 times the noise (more on
borders under 2000 pixels), all along it and with a sharp end, it is left out with those outside it, and a note says so. The rest of the image is measured as if it ended there. A star, a galaxy, a trail or a nebula does not do that. Borders under 256 pixels are not looked at.

This is common: 12 of 12 ZTF quadrants, of 6 exposures, had one or more, and in 7 of them that row alone gave from 41 to 192 false sources. As a test, 240 cuts from the inside of four real fields, two of them crowded and one in Orion, lost
no line; and of the same cuts with a fault added, 236 lost those lines and no other (the rule was adjusted with the first half: in the other, 120 of 120).

If there is nothing to measure, it fails with code 1 and an explanation: no data, no noise, a damaged file. An empty table means that it looked and there was nothing over the threshold.

## How

1. The sky and its noise are measured in zones of 64 pixels, cut at 3 sigma, with the mode of Bertin & Arnouts (1996). A zone that differs from its neighbours gives
   way to their median, unless its noise is normal: then it is a slope. Steep zones are measured again without their slope. In between, cubics.
2. The width of the stars is the most repeated one among the bright sources.
3. The noise of the sums used later is measured by doing them on the sky itself, because in stacked images the pixels are not independent
   (like Labbé et al. 2003).
4. The image, over its noise, goes through a Gaussian as wide as the stars: the best filter to detect them. What passes 5 is a source.
5. Its pixels are those connected to it over 2.5.
6. In an image less smoothed, pixels are taken from the brightest down. Each one joins a neighbour or starts a new source, and two that meet stay apart if the lower one
   stands out by 3 sigma and 5% (the idea of growing from the top is that of the clumps of Akhlaghi & Ichikawa 2015).
7. The position is where a Gaussian window stops moving; the flux of a star, what that window sees. How much it misses is learnt from the good stars of the image.
8. Size and shape are those of the Gaussian that adapts to the source (Bernstein & Jarvis 2002).
9. Sources that touch are measured again and again, each time without the others.
10. The flux of what is wider than a star is the sum within 2.5 of its Kron radii (Kron 1980).

## How well it finds

`scripts/detect_benchmark.py quality` puts false stars, pairs and small galaxies in real images, with the profile of the stars of each one, and looks for them. The false detections are those of the same image with its sign
changed, where there is nothing to find. SExtractor 2.28.2 and Gnuastro 0.24 (NoiseChisel, Segment and MakeCatalog, with the options they bring) are the comparison.

The method was tuned with ZTF (a sparse field and Orion), SDSS (a), a Pan-STARRS stack and synthetic images. **The five of this table were not used for it**, although the crowded field and M 31 were looked at on the way. Of each program, the setting shown is the most sensitive one tried that
does not give many more false detections than Gnuastro; in M 31 and the crowded field, our default. Tried: 3.5, 4, 4.5 and 5; of SExtractor, 1, 1.5, 2 and 3.

| Image | Program | False | Found, % at S/N 5-6 | 6-8 | 8-12 | 12-30 | over 30 | Pairs at 2-3 widths, % |
|---|---|--:|--:|--:|--:|--:|--:|--:|
| SDSS | **astrocrab 4.5** | 0 | 19 | 63 | 94 | 100 | 100 | 85 |
| | Gnuastro | 7 | 3 | 2 | 41 | 96 | 100 | 69 |
| | SExtractor 1.5 | 5 | 16 | 52 | 90 | 99 | 100 | 83 |
| ZTF, M 101 | **astrocrab 4.5** | 19 | 10 | 30 | 80 | 98 | 100 | 52 |
| | Gnuastro | 22 | 5 | 7 | 25 | 72 | 98 | 12 |
| | SExtractor 2 | 38 | 0 | 1 | 20 | 89 | 98 | 26 |
| Pan-STARRS, one exposure | **astrocrab 4.5** | 156 | 9 | 38 | 84 | 99 | 100 | 79 |
| | Gnuastro | 130 | 16 | 41 | 66 | 96 | 100 | 78 |
| | SExtractor 1.5 | 173 | 9 | 25 | 73 | 99 | 99 | 84 |
| ZTF, M 31 | **astrocrab 5** | 162 | 5 | 24 | 73 | 97 | 99 | 44 |
| | Gnuastro | 68 | 8 | 18 | 39 | 78 | 95 | 5 |
| | SExtractor 3 | 71 | 0 | 0 | 0 | 57 | 97 | 12 |
| ZTF, crowded | **astrocrab 5** | 1 | 2 | 2 | 13 | 76 | 97 | 57 |
| | Gnuastro | - | | | | | | |
| | SExtractor 3 | 109 | 2 | 1 | 3 | 47 | 93 | 40 |

Here "S/N" is that of a star measured in the best possible way with the noise of that image, so the same star counts the same for all the programs.
With the added stars Gnuastro stopped in the crowded field, also with smaller tiles: it needs empty sky to compare with, and there was none left. Without them it works, below.

In M 31, 98 of our 162 have a flag, and in the Pan-STARRS exposure, 146 of 156: they are the edges of what is missing or saturated.

On a synthetic sky of 4 million pixels, with 8 false detections each:

| | Found, % at S/N 4-5 | 5-6 | 6-8 | 8-12 | 12-30 |
|---|--:|--:|--:|--:|--:|
| Stars, **astrocrab 4.5** | 16 | 40 | 77 | 99 | 100 |
| Stars, Gnuastro | 8 | 21 | 48 | 88 | 100 |
| Small galaxies, **astrocrab 4.5** | 6 | 15 | 35 | 62 | 98 |
| Small galaxies, Gnuastro | 0 | 7 | 26 | 52 | 94 |

By default (5), astrocrab gives 0 or 1 false detections in that sky, and 50 to 70 with 4.

Gnuastro was also tried with a kernel like the stars and smaller minimum areas: it finds many more faint ones, but with hundreds or thousands of false ones. Someone who knows it better could do better with it.

### How well it measures

Isolated stars with S/N from 30 to 100. "Over its error" is the spread divided by the error given: it should be 1.

| Image | Program | Flux, median error % | its spread, % | over its error | Position, spread in pixels | over its error |
|---|---|--:|--:|--:|--:|--:|
| SDSS | **astrocrab** | 0.0 | 2.4 | 0.87 | 0.037 | 0.89 |
| | Gnuastro | -4.4 | 7.1 | 0.94 | 0.128 | |
| | SExtractor | -2.7 | 6.9 | 1.62 | 0.039 | 0.82 |
| ZTF, M 101 | **astrocrab** | -3.4 | 3.9 | 1.11 | 0.043 | 0.77 |
| | Gnuastro | -9.0 | 10.6 | 1.37 | 0.164 | |
| | SExtractor | -9.5 | 7.0 | 1.46 | 0.043 | 0.85 |
| Pan-STARRS, one exposure | **astrocrab** | -2.3 | 3.3 | 0.87 | 0.091 | 0.96 |
| | Gnuastro | -11.7 | 8.6 | 2.23 | 0.195 | |
| | SExtractor | -6.1 | 7.0 | 1.93 | 0.093 | 1.09 |
| ZTF, M 31 | **astrocrab** | **-9.7** | 3.1 | 1.59 | 0.040 | 0.79 |
| | Gnuastro | -4.4 | 15.1 | 2.09 | 0.204 | |
| | SExtractor | -11.0 | 7.3 | 1.70 | 0.042 | 0.98 |
| ZTF, crowded | **astrocrab** | **+7.1** | 5.5 | 0.94 | 0.049 | 0.63 |
| | SExtractor | -1.1 | 14.5 | 2.56 | 0.047 | 0.97 |

The fluxes of Gnuastro and the automatic ones of SExtractor sum an area, which is right for any shape and noisier for a star. Ours is better for stars because it supposes that they are stars.

### Against a catalogue

The same images against Pan-STARRS DR2, which is deeper:

| Image | Program | Sources | They are in Pan-STARRS, % | Found, % at r 17-18 | 18-19 | 19-20 | 20-20.5 | Flux, scatter in magnitudes |
|---|---|--:|--:|--:|--:|--:|--:|--:|
| ZTF, sparse | **astrocrab 5** | 3672 | 97.9 | 94 | 86 | 86 | 87 | 0.072 |
| | Gnuastro | 2725 | 90.9 | 93 | 85 | 79 | 60 | 0.086 |
| | SExtractor 1.5 | 3525 | 98.2 | 94 | 86 | 85 | 87 | 0.082 |
| ZTF, crowded | **astrocrab 5** | 4401 | 99.7 | 94 | 87 | 69 | 18 | 0.074 |
| | Gnuastro, small tiles | 4451 | 99.3 | 89 | 77 | 59 | 32 | 0.184 |
| | SExtractor 1.5 | 4633 | 99.4 | 87 | 76 | 62 | 39 | 0.196 |
| ZTF, M 31 | **astrocrab 5** | 540 | 97.4 | 94 | 95 | 93 | 80 | 0.046 |
| | Gnuastro | 502 | 89.4 | 94 | 94 | 78 | 44 | 0.106 |
| | SExtractor 1.5 | 524 | 97.1 | 94 | 94 | 92 | 76 | 0.065 |

### Where it loses

- **The faintest of a crowded field**: past magnitude 20 Gnuastro and SExtractor find more, because our filter is wider than the space between stars.
- **Close pairs in Pan-STARRS**: SExtractor separates 84% at 2 to 3 widths and we 79%; at 1.2 to 2, 44% and 37%.
- **The faintest of the Pan-STARRS exposure**: Gnuastro finds as many or more below S/N 8, with slightly fewer false ones.
- **Around M 31**: more false detections than Gnuastro. Most have a flag.
- **Total flux**: in M 31 we lose 10% of the light of a star, and in the crowded field we add 7%. It is nearly the same for all the stars of an image, so a zero point measured with them removes it.
- **Faint extended light**: it is not looked for. NoiseChisel is made for it.

## How fast

Whole programs, from the FITS file (already in memory) to the written catalogue, in seconds: the median. Ryzen 7 7735U, 8 cores; 25 December 2026. Astrocrab is the binary that is published, for any processor;
Gnuastro 0.24 was compiled here with `-O3 -march=native`. The 0.23 package of Debian took between 8% less and 16% more, and never came near astrocrab either (it was not tried with the largest crowded image).

| Image | Threads | **astrocrab** | Gnuastro, quick way | Gnuastro, whole | SExtractor | Against the quick way | Against the whole |
|---|--:|--:|--:|--:|--:|--:|--:|
| 1024 x 1024, few sources | 1 | **0.058** | 0.555 | 1.31 | 0.092 | 9.6 times | 23 times |
| | 8 | **0.039** | 0.242 | 0.438 | 0.088 | 6.1 | 11 |
| 1024 x 1024, crowded | 1 | **0.158** | 0.596 | 2.35 | 0.437 | 3.8 | 15 |
| | 8 | **0.071** | 0.258 | 0.780 | 0.420 | 3.6 | 11 |
| 3072 x 3072, few | 1 | **0.300** | 4.56 | 12.1 | 0.586 | 15 | 40 |
| | 8 | **0.139** | 1.58 | 3.79 | 0.521 | 11 | 27 |
| 3072 x 3072, crowded | 1 | **1.67** | 12.5 | 42.9 | 13.0 | 7.5 | 26 |
| | 8 | **0.543** | 2.99 | 15.5 | 9.54 | 5.5 | 28 |
| 8192 x 8192, few | 1 | **1.53** | 33.5 | 85.6 | 3.89 | 22 | 56 |
| | 8 | **0.460** | 9.88 | 26.7 | 3.55 | 21 | 58 |
| 8192 x 8192, crowded | 1 | **10.6** | 107 | 532 | 82.7 | 10 | 50 |
| | 8 | **3.21** | 24.9 | 164 | 78.0 | 7.8 | 51 |

- **Whole**: NoiseChisel, Segment and MakeCatalog, the usual way. **Quick way**: the shortest we found to a catalogue with Gnuastro: sky, filter, connected pixels and MakeCatalog. It does less than astrocrab, because it does not separate sources that touch.
- **Memory**, at 8192 x 8192 with one thread: astrocrab 277 MB (373 crowded), Gnuastro 1.7 and 2.2 GB (the quick way, 0.8 to 1.2), SExtractor 185 and 135.
- **By steps**, 3072 x 3072, few sources, one thread. The sky: 0.03 s, and `aststatistics --sky` 1.8. Filtering, separating and measuring: 0.10 s, and `astconvolve` alone 2.5.
- **How it was measured.** The programs took turns, and each waited for free cores, because other work shares the computer: 14 of more than 600 did not get them.
  Ten runs each, but fewer of the slow ones: from 3 to 9, and of the whole Gnuastro in the largest crowded image, 1 and 2. The slowest of astrocrab were always faster than the fastest of Gnuastro.
- **Bad borders** came after this table. Leaving them out takes 4 to 18% more, only where there are any, because the sky is measured again. With other ZTF images that have them, and the Debian package, the median of the quick way
  was still from 3.3 to 29 times ours in the same twelve cases.
- **The images** are ZTF ones; the largest is one of them repeated as in a mirror. In the crowded ones Gnuastro stops with its usual options, so it got smaller tiles and looser limits.

**What Gnuastro does in that time and we do not.** NoiseChisel looks for light far under the noise of a pixel, of any shape and without supposing how the stars are. It decides what is real by comparing with the noise of the
image itself, and Segment tells objects from the clumps in them. MakeCatalog can measure over a hundred things. We only look for compact sources, and that is why it is so much quicker.

`scripts/detect_benchmark.py speed` repeats the table.

## What not to trust

- **Large galaxies.** One that fills several zones of 64 pixels becomes part of the sky, and its arms and knots come out as many sources. In M 51 there are hundreds.
- **Close pairs.** Two stars closer than 1.2 times their width come out as one. Between 1.2 and 2, often too. The errors of blended sources fall short: up to twice when the stars are under two pixels wide.
- **Very crowded fields.** The faint ones raise the noise and are lost, and fluxes come out some 7% too large: it does not fit all the stars at once.
- **Fluxes at the threshold.** Near S/N 5 they are too large, by about a tenth: of the sources that are there, those that the noise makes brighter are the ones found.
- **All the light.** What is far from the centre is not counted: usually 1 to 4% of a star, and up to 10% in the worst image. Galaxies between S/N 10 and 30 that are hardly wider than a star lose more, up to a fifth.
- **Stars that are not like the others.** The flux of a star supposes that it is as wide as most of the image. One a third wider comes out about 10% too faint, and a narrower one too bright.
- **The width of stars under two pixels wide.** If one falls in the centre of a pixel, its own width cannot be measured, and `fwhm_pixels` gives that of the window, 2.59. In a ZTF image that was half of the bright ones.
- **Bright stars.** Their spikes and halos may come out as sources, and those of a saturated one are not all marked.
- **The gaps of an image.** Next to missing pixels there are more false sources, almost all with `bad_pixels`.
- **Images with very few counts per pixel** (X-rays, for instance): it needs a sky with noise. It refuses the clearest cases.
- **Flags are clues.** `cosmic_ray` is not reliable if the stars are under two pixels wide, because then a star can be almost as sharp.
