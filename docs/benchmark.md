# How often is it right?

Measured on 24 December 2026 with version 0.6.0 (just before its failure log was added, which does not touch the matching) and
340 positions drawn at random from published lists, each moved by a random error of 0.5" per axis, like that of a real
detection. `scripts/benchmark.py` draws the sample and scores the answers. No rule was changed after seeing these results.

| Object | Taken from | Tested | Right type | At least found |
|---|---|---|---|---|
| Supernovae since 1995 | Asiago | 80 | 80 | 80 |
| Galaxies | 2MASS Redshift Survey | 30 | 30 | 30 |
| Quasars | Véron-Cetty & Véron 13 | 30 | 30 | 30 |
| Variable stars | ASAS-SN | 30 | 26 | 29 |
| Cataclysmic variables | Ritter & Kolb | 20 | 20 | 20 |
| Asteroids, at a past date | JPL Horizons | 30 | 30 | 30 |
| White dwarfs | Gentile Fusillo et al. 2021 | 20 | 17 | 20 |

"Right type" needs a source that says what the object is, within 3 sigma. "Found" is any record within 3 sigma.

Some archives failed during the test, and it still counts as it came out: the ESA Gaia archive in 87 of 340 questions, SkyBoT in 43,
ALeRCE in 31 and SIMBAD in 8. Gaia in VizieR and JPL, the backups, answered every time.

- **Asteroids:** 30 new ones, not those used in 0.5.0 to find faults. JPL covered for SkyBoT when it failed.
- **Variable stars:** the four misses came out as `uncertain` or `listed`, never as `not_found`.
- **White dwarfs:** only "star" is asked for. the three others came out as `uncertain` or `listed`: SIMBAD only has them as candidates.

## Empty places

Of 100 random points, 43 were `not_found`, 31 `uncertain`, 22 `listed`, 3 `inconclusive` and 1 `identified`. The surveys are so
deep that a third of the points have something faint within 3 sigma by chance (error of 0.7"). None had a match that could
have explained a transient.

## Is `chance` right?

At 300 random points in 12 fields, a source should give a chance below 5% at 5% of them at most. They gave from 0 to 3%, except NED (6.0%)
and the Legacy Surveys (7.7%). NED takes the best of several types, and that adds up. Points of the same field share neighbours, so
these figures are rough: read it as the size of the risk, not as a figure with decimals.

## Host galaxies

Measured on the 80 supernovae of the table:

| | Right |
|---|---|
| Most likely host | 68 of 80 |
| When it says it is sure | 66 of 73 |

An earlier sample of 75 gave 71 and 66 of 68, so expect it to be wrong in about one of ten. The reference is the galaxy named by
Asiago, accepted by name or by position. Many misses are small entries of a single survey next to the supernova: a piece of
the galaxy, or a real one behind it.

## Speed

A single lookup took 8 to 9 s in two tries; when SkyBoT fails and JPL has to answer, several minutes. The batch of 340, eight at a
time, took about an hour: JPL covered for SkyBoT, and it only takes one question at a time. Many positions of one image go faster: 40 in 45 to 99 s. The archives set the pace: only a few requests at a time go to each.

## What this does not show

- The objects are well known, and some of the sources took them from these same lists. It proves that Astrocrab asks, reads
  and decides well; it does not prove that the archives know everything.
- The samples are small: 30 of 30 still allows an error rate of up to 10%.
- There is no comparison with [Sherlock](https://github.com/thespacedoctor/sherlock), whose public service needs an account.
