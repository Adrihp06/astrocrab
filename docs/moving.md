# `moving`: what moves between exposures of the same sky?

```sh
astrocrab moving lights/*.fits                                   # local: tracks, defects, nothing asked of anyone
astrocrab moving a.fits b.fits c.fits --times times.csv          # files with no date, or a simulated sequence
astrocrab moving lights/*.fits --ephemeris sat.csv --ephemeris mb.csv
astrocrab moving lights/*.fits --online --observatory 568        # also ask SkyBoT and JPL SB-ident
astrocrab moving lights/*.fits --candidates pending.csv --animation check.gif --report moving.json
```

`moving` reads the exposures and never writes them. At least three need a date; with fewer it exits 4 and says so. It
works with no catalogue and no network. Every output (`--report`, `--candidates`, `--animation`) is refused if it is one
of the inputs (also through a link), the `--times` file or an `--ephemeris` file.

## Method

1. **Detection** in every exposure with the same detector as `detect` (`--threshold`, `--min-size`).
2. **Time.** The middle of the exposure in UTC (without `EXPTIME` the middle is not known: the start is used and the report says
   it may be off by half the exposure): `DATE-OBS` (or `MJD-OBS`) plus half of `EXPTIME`. WISE-style `MJD_OBS` and
   `DATE_OBS` name the middle only if their card comments say so. Otherwise the reported time is treated as the start.
   In 0.7.0, the archive times must be readable as UTC and agree to within one second after accounting
   for the exposure. If they conflict, the exposure is left out and the report gives the reason in `no_time_because`.
   `--times` (`file,utc[,exposure_s]`) supplies times. The report marks
   them `supplied_by_user`. A row that matches no input is an error. An exposure without a time is listed and left out.
3. **Plane.** Detections are projected on the tangent plane around the mean pointing (east and north, arcseconds), so RA = 0
   and the poles are not special. A track is a straight line at a steady rate on that plane.
4. **Sensor defects first.** The sky position of a detection is mapped into the other exposures. Where the pointing differs
   by more than 3 pixel tolerances, a source at the same *sensor* pixel (`--pixel-tolerance`) in at least three exposures is
   a `fixed_pixel`. A line of at least 5 sources (and mean + 5 sigma) over 20 pixels or more, repeated on the same sensor
   line in an exposure that moved, is a `hot_column` or `hot_row`. If the exposures do not move relative to each other this
   cannot be evaluated: the report says that a defect cannot be told from a star, and nothing is claimed.
5. **Static sources** (the same sky position in at least 60% of the exposures that cover it) are set aside, unless a source
   is more than 3 times brighter than the median of its fixed matches (a mover over a star).
6. **Track search.** Pairs of detections seed a linear prediction, refitted by least squares. A track needs at least
   `--min-frames` members (default: half of the dated exposures, at least 3), a displacement of at least `--min-motion`
   (default: 3 tolerances), an rms of at most half the tolerance and a rate of at most `--max-rate`. Gaps and outliers are
   tolerated: a missing exposure is listed with its predicted position. Where two tracks compete for a source, or two
   sources are within tolerance of a prediction, the candidate is marked `ambiguous`.
7. **Chance control.** The search is repeated `--control-trials` times on the same sources shifted at random. If chance makes
   as many tracks as were found, the report warns. Restrict `--max-rate` and raise `--min-frames` when it does.

Units: rate in arcseconds per hour (also per minute), position angle in degrees from north towards east, positions in
degrees, times in UTC with their date. The error of each is the least-squares one and is in the report.

## Known data, kept apart from the observation

The report keeps four things separate: **observations** (what was measured), **comparison with known data** (with the source
cited), **candidates** (what is still pending) and **coverage** (what was not examined). Having no match is never a
discovery, and no coverage is never an absence.

* **Ephemerides (`--ephemeris`)**: CSV with `name,utc,ra_deg,dec_deg[,kind,sigma_arcsec]` and optional comment lines
  `# observer: geocentre | mpc:CODE | geodetic:LAT,LON,H | unknown`, `# kind: minor_body | satellite` and
  `# source: ...` (cited in the result). Values are interpolated only between samples, never beyond them (largest gap 6 h
  for a minor body, 60 s for a satellite; bodies with sparser samples are listed as not evaluable).
* **Observer.** A satellite is compared only if the ephemeris observer is the same as the image's (from `--observatory`,
  `--site` or the header). Otherwise its status is `not_evaluable` (a satellite seen from a site and from the geocentre
  differ by degrees). A space telescope (read from `TELESCOP`) is never taken for a ground site.
* **Identity**, from the strongest to the weakest claim:
  `matched` (at least two epochs, all within `--match-tolerance`, velocity consistent, **and the ephemeris states the same
  observer as the image**); `positionally_compatible` (the same, but the ephemeris says `unknown` or another place, so the
  agreement is only in position: not a confirmation, since for a nearby body the observer changes the position by seconds
  of arc); `one_epoch_only`, `ambiguous` (several bodies agree), `no_match_in_data_consulted` (it says nothing about the
  sky), `track_ambiguous`, `not_evaluated`. A single coincidence never gives an identity. Asteroids and satellites are not
  mixed: the class comes from the ephemeris, never from the speed.
* **What "cited" means.** The citation is the file given to `--ephemeris`, with its own `# source:` line copied as written.
  The program cannot tell whether a file holds published data, a prediction or a simulation; it says "data supplied in".
  The match tolerance is wide on purpose (default twice the track tolerance, at least 3 arcsec): the report lists the
  largest actual separation, which is the number to read.
* **`--site` and `--observatory`** both give the place of the camera, so they cannot be used together (the command is
  refused). Without either, the observer comes from `OBSCODE`/`MPCCODE`, then `OBSGEO-B/L/H`, then a space telescope read
  from `TELESCOP` (never taken for a ground site), and otherwise it is unknown. `--online` needs an MPC code: a `--site`
  gives satellites and ephemerides a place, but SkyBoT and JPL are not asked.
* **Satellites, reproducibly:**
  `uv run --with sgp4 --with astropy scripts/satellite_ephemeris.py ISS.tle --site LAT,LON,H --start UTC --seconds 600 --step 10 --out sat.csv`
  uses SGP4 and astropy (TEME to topocentric) and refuses elements more than 14 days from the epoch.
* **Services (`--online`)**: SkyBoT and JPL SB-ident at up to `--online-epochs` epochs of up to `--online-candidates`
  candidates, with an MPC code. A service that does not answer, or does not know the observer, goes in `incomplete` and the
  exit code is 2.

## Outputs and exit codes

JSON `schema: astrocrab.moving`, `version: 1`. `--candidates` is a CSV with one row per exposure of each pending candidate
(also the predicted but undetected ones, marked). `--animation` is a GIF made from the FITS pixels, all exposures
reprojected on one north-up tangent grid with a stretch for each, solid rings where detected, dashed where predicted,
magenta for sensor defects; `--animation-candidate N` crops and magnifies. It needs no library.

Exit codes: `0` ran and everything was used; `2` ran but something was unusable or incomplete (a service, a search budget,
an ephemeris); `4` fewer than three exposures have a date; `1` cannot run.

## Reading the numbers

The error of a detection (`position_error_arcsec`) is the formal error of its centroid and leaves out the systematic
ones; the scatter about the fitted line (`fit.rms_arcsec`, `residual_arcsec`) is the honest one. For 128 Nemesis in the four
WISE frames the scatter is 0.15 to 0.19 arcsec, and the measured positions differ from the IRSA MOST tutorial table by
0.31, 0.24, 0.25 and 0.24 arcsec, mostly across the track: a nearly constant offset between the measured centroids (WISE
astrometry plus our centroid) and the table, not noise of the fit. It is far below the tolerance (5.5 arcsec) and the
pixel (2.75 arcsec), and no better is claimed.

## Controls and measurements

`scripts/moving_controls.py BINARY make` writes a small control set (11 MB) with `EXPECTED.md`/`EXPECTED.json`;
`... measure` reproduces the recall and false-positive tables of the plan. `scripts/moving_real_nemesis.py BINARY`
downloads four WISE W2 frames of the asteroid 128 Nemesis (checking their SHA-256) and the IRSA MOST tutorial positions
and checks the candidate against them. `scripts/satellite_ephemeris.py` makes the satellite ephemerides.

## Limits

* A mover that moves less than about 3 tolerances over the whole set is indistinguishable from a static source.
* A mover over a fixed star is found only if it is clearly brighter than the star.
* Aligned exposures cannot tell a sensor defect from the sky; none is claimed.
* The model is a straight line at a steady rate; trailing during an exposure, curvature (close approaches, satellites over
  long arcs) and parallax are not modelled. Satellites need a cadence short enough for the line to hold.
* A spacecraft as observer is not understood by SkyBoT, and JPL SB-ident needs a state vector for it: the Solar System
  services answered "not supported" / HTTP 400 for WISE (C51), which is reported, not hidden.
* Not found is not absent: a candidate that matches nothing in the data consulted is a candidate, not a discovery.
* No machine learning and no astrophysical classifier. There is no Gnuastro equivalent of `moving`, so no speed
  comparison was made.
