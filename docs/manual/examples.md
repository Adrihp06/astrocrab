These files are **simulations made for this manual**. Stars, the galaxy and the noise are generated from a fixed seed by scripts in
the repository (`scripts/compare_examples.py` and `scripts/moving_controls.py`), not taken from any observation, and the sky
positions and dates have no astronomical meaning. They carry no private header, name or path. Use them to see what the commands print,
never as evidence about the sky.

The real image of this site is [sky.fits](../sky.fits), a Legacy Surveys cutout with its credit on the [home page](../index.html#tutorial)
and in the [guided tutorial](guide.html).

Image credit: [Legacy Surveys / D. Lang (Perimeter Institute)](https://www.legacysurvey.org/acknowledgment/), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). `sky.fits` is cut to 256 × 256 pixels from Legacy Surveys DR10, band r, and is otherwise unmodified. Any grey-level stretch, circle or label shown in a viewer or picture is added by Astrocrab, not part of the image.

## Compare: a measured residual and a negative control

Download [science.fits](../examples/compare/science.fits), [reference.fits](../examples/compare/reference.fits) and
[science_no_transient.fits](../examples/compare/science_no_transient.fits) (each 262 KB, 256 × 256 pixels, 0.5 arcsecond per pixel, band r),
with the optional [catalogue_galaxy.csv](../examples/compare/catalogue_galaxy.csv) and their [SHA256SUMS](../examples/compare/SHA256SUMS). In `science.fits` the script adds a faint source of **15000 counts** 4.5 arcseconds east and
3 arcseconds south of the centre of the simulated galaxy. `science_no_transient.fits` is the same sky without it.

```sh
astrocrab compare science.fits reference.fits --output out
```

Results with Astrocrab 0.6.3, 26 December 2026:

```text
status: compared (exit 0)
registration: ok - 30 stars in common, 30 used, polynomial order 0, WCS offset 0.00 arcsec, scatter 0.029 px after the fit
PSF: stars 3.399 px (science) and 2.599 px (reference); the reference was blurred to 3.399 px
residuals at 5 sigma or more: 1 positive, 1 negative
  positive 1: x 136.23 y 132.05  flux 15097.8270 +- 104.5211  144.4 sigma  chi2 0.14
  negative 1: x 150.68 y 32.59   flux -155.6708 +- 31.6546  -4.9 sigma  chi2 1.15
```

The positive residual recovers the injected flux (15098 against 15000, 0.7 % higher, within a few errors of 105). The run also lists
one **negative** residual, at −4.92 sigma in `residuals.csv`, at the edge of the threshold of the listing. It is left as the program
measured it: nothing here is removed or tuned. Negative residuals are the control for artefacts, but a source that faded or moved away is also
negative, so they are not only noise. Both come from the files you download, with the exact executable of this release, and are in your
own `out/residuals.csv`.

To see associations, give a small catalogue with the position of the simulated host
([catalogue_galaxy.csv](../examples/compare/catalogue_galaxy.csv)):

```sh
astrocrab compare science.fits reference.fits --catalogue catalogue_galaxy.csv --output out
```

```text
  positive 1: ... flux 15097.8270 +- 104.5211  144.4 sigma  chi2 0.14
      catalogue: Simulated host galaxy at 5.40" (file catalogue_galaxy.csv)
  negative 1: ... flux -155.6708 +- 31.6546  -4.9 sigma  chi2 1.15
      catalogue: no_object_within_radius_in_the_catalogues_asked
```

The residual is listed with the host galaxy 5.40 arcseconds away as an association and it is still there: an association is a coincidence
of positions, not an explanation. In this run the positive residual carries no `on_reference_source` flag.

Now the control with nothing injected:

```sh
astrocrab compare science_no_transient.fits reference.fits
```

```text
residuals at 5 sigma or more: 0 positive, 0 negative
no positive residual reaches the threshold. This is not a statement that nothing changed: only what lies inside the compared pixels and above the flux limit was tested.
```

The 5 sigma limit for a point source is 158 counts. The reference would hide a source fainter than that, and nothing in
a file of this size says what is below it. See [compare](compare.html).

## Moving: four simulated exposures

Download [clean_1.fits](../examples/moving/clean_1.fits), [clean_2.fits](../examples/moving/clean_2.fits), [clean_3.fits](../examples/moving/clean_3.fits) and [clean_4.fits](../examples/moving/clean_4.fits) (262 KB each, 1 arcsecond per pixel, header `TELESCOP = SIMULATED`,
`OBSCODE = 568`) with their [SHA256SUMS](../examples/moving/SHA256SUMS). Exposures are 30 minutes apart. A simulated mover crosses the field at
12 arcseconds per hour.

```sh
astrocrab moving clean_1.fits clean_2.fits clean_3.fits clean_4.fits
```

```text
Sources: 160 measured; 156 fixed in the sky; 0 on the sensor defects; 4 in tracks
Chance control: the same search on randomly moved sources found [0, 0, 0] tracks in 3 trials
Candidates (pending review; none is an identification or a discovery): 1
  C1: 11.99 +/- 0.01 arcsec/hour towards position angle 43.4 +/- 0.1 deg (from north to east), in 4 of 4 exposures
      identity: not_evaluated: the track was not compared with any data that cover it
```

The track agrees with the 12.0 arcseconds per hour that the script wrote. The line `Sensor defects: not evaluable` appears because the four
exposures point at the same place, so a fixed hot pixel cannot be told from a fixed star. The chance control and the "not evaluated" identity are the point of the exercise.
The tracks are a candidate list, not a result. See [moving objects](moving.html).

## Reproduce

Regenerate every file from a checkout with `python3 scripts/compare_examples.py OUTDIR` and
`python3 scripts/moving_controls.py BINARY make OUTDIR`, then compare their SHA-256 with the lists above.
