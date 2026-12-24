# How often is it right?

Measured on 24 December 2026 with 340 positions drawn at random from published lists, each moved by a random error of
0.5" per axis, like that of a real detection. `scripts/benchmark.py` draws the sample and scores the answers.

**SIMBAD was down in every server during the whole test.** These are results without it.

| Object | Taken from | Tested | Right type | At least found |
|---|---|---|---|---|
| Supernovae since 1995 | Asiago | 80 | 80 | 80 |
| Galaxies | 2MASS Redshift Survey | 30 | 30 | 30 |
| Quasars | Véron-Cetty & Véron 13 | 30 | 30 | 30 |
| Variable stars | ASAS-SN | 30 | 29 | 30 |
| Cataclysmic variables | Ritter & Kolb | 20 | 20 | 20 |
| Asteroids, at a past date (version 0.4.0) | JPL Horizons | 30 | 24 | 27 |
| The same ones, with version 0.5.0 | JPL Horizons | 30 | 30 | 30 |
| White dwarfs | Gentile Fusillo et al. 2021 | 20 | 15 | 20 |

"Right type" needs a source that says what the object is, within 3 sigma. "Found" is any record within 3 sigma: for
three asteroids of the first row that only count as found, it is a detection in ZTF or ALeRCE that may be unrelated.

- **Asteroids:** SkyBoT failed in about one of ten questions. The three that were not found came out as `inconclusive`.
  Version 0.5.0 asks JPL when SkyBoT fails, and asks SkyBoT for wider circles, because in small ones it leaves out asteroids without saying so. These 30 were
  used to find both faults, so 30 of 30 is not an independent measure.
- **White dwarfs:** only "star" is asked for. Gaia measures the five others too poorly to be sure.

## Empty places

Of 100 random points, 72 were `inconclusive` (SIMBAD did not answer), 21 `listed`, 6 `uncertain` and 1 `identified`.
None was called `not_found`, since an essential source was missing. The surveys are so deep that about one point in four
has something faint within 3 sigma by chance (error of 0.7"). In one point, a match could have explained a transient.

## Is `chance` right?

At 300 random points in 12 fields, a source should give a chance below 5% at 5% of them at most. They gave from 0 to 3%, except NED (6.0%)
and the Legacy Surveys (7.7%). NED takes the best of several types, and that adds up. Points of the same field share neighbours, so
these figures are rough: read it as the size of the risk, not as a figure with decimals.

## Host galaxies

The rules were corrected after looking at the first 80 supernovae, so they were measured again on 75 others.

| | Right |
|---|---|
| Most likely host | 71 of 75 |
| When it says it is sure | 66 of 68 |

The reference is the galaxy named by Asiago, accepted by name or by position. The misses are small entries of
the Legacy Surveys next to the supernova: a piece of the galaxy, or a real one behind it.

## Speed

A single lookup took 8 to 9 s in two tries; when SkyBoT or a mirror hangs, up to 90 s. The batch of 340, eight at a time,
took 32 minutes. The 30 asteroids with version 0.5.0, each with its own place and date, took about 11 minutes. Many positions of one image go faster: 40 in 45 to 99 s. The archives set the pace: only a few requests at a time go to each.

## What this does not show

- The objects are well known, and some of the sources took them from these same lists. It proves that Astrocrab asks, reads
  and decides well; it does not prove that the archives know everything.
- The samples are small: 30 of 30 still allows an error rate of up to 10%.
- There is no comparison with [Sherlock](https://github.com/thespacedoctor/sherlock), whose public service needs an account.
