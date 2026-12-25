# How often is it right?

Measured on 24 December 2026 with version 0.6.0 (just before its failure log was added, which does not touch the matching) and
340 positions drawn at random from published lists, each moved by a random error of 0.5" per axis, like that of a real
detection. `scripts/benchmark.py` draws the sample and scores the answers. No rule was changed after seeing these results, except that of the
host galaxy, which has its own measurement below.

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

Measured again on 25 December 2026, with more supernovae and a new rule ([design](design.md#host-galaxy)). The rule was chosen on 265
supernovae, frozen in a commit, and only then scored, once, on 300 others in other galaxies. The list of those 300 was written down
before asking any archive about them ([lists](hosts)). Old and new rule read the same recorded answers. In brackets, 95% intervals.

| 300 supernovae of the test | Rule of 0.6.1 | New rule |
|---|---|---|
| Most likely host is right | 270: 90.0% (86.1 to 92.9) | 281: 93.7% (90.3 to 95.9) |
| Right when it says it is sure | 255 of 267: 95.5% (92.3 to 97.4) | 269 of 272: 98.9% (96.8 to 99.6) |
| It is sure in | 89% | 91% |

| 265 supernovae of development | Rule of 0.6.1 | New rule |
|---|---|---|
| Most likely host is right | 239: 90.2% (86.0 to 93.2) | 246: 92.8% (89.1 to 95.4) |
| Right when it says it is sure | 223 of 236: 94.5% (90.8 to 96.8) | 231 of 234: 98.7% (96.3 to 99.6) |
| It is sure in | 89% | 88% |

In the test, the new rule fixed the most likely host of 12 and broke 1. Of the sure answers it dropped 7 wrong ones and 2 right
ones, and gained 14, all right.

- **Fixed:** the host of SN 2008ct is UGC 11878, and before it was a piece 1.2" away that only image surveys list.
- **Broken:** SN 2011dt, in UGC 9233. DESI took a spectrum 0.5" from the supernova, so that piece has a redshift and a size in
  three sources, and passes for a companion.
- **Still sure and wrong:** that one, SN 1999bo and SN 1996Y. In the last two, the answer is 0.5" to 1.4" from the supernova and Asiago
  puts the galaxy 8" and 15" away: the reference may be wrong. They count as errors.

The reference is the galaxy named by Asiago, by name or by position; the position comes from the offset of the supernova and, for galaxies
with a name, also from SIMBAD. Earlier versions used only the offset, and gave 68 of 80, and 66 of 73 when sure. In 5 of the 300 the
name and the offset are over 10" apart (SN 1997T, 1999gw, 2001en, 2003kw, 2009kn). Without them: 277 of 295, and 266 of 269 when sure.

### Entries that a supernova brought to the archives

A new light has none of these: "SN 2012S HOST" in NED, "Anon J120749-2000" in SIMBAD, and numbers such as 5068138 in GLADE+, which are the
supernova itself. In the test, 48 of 300 positions have one within 60". Without them:

| 300 supernovae of the test | Rule of 0.6.1 | New rule |
|---|---|---|
| Most likely host is right | 271: 90.3% (86.5 to 93.2) | 282: 94.0% (90.7 to 96.2) |
| Right when it says it is sure | 255 of 264: 96.6% (93.6 to 98.2) | 269 of 272: 98.9% (96.8 to 99.6) |

So the result does not rest on them. Only those that show in the name can be found: a redshift measured because of the supernova cannot.

### Which hosts

| Test | Number | Most likely, old | Most likely, new | When sure, old | When sure, new |
|---|---|---|---|---|---|
| Without a diameter in Asiago | 48 | 30 | 36: 75.0% (61.2 to 85.1) | 29 of 38 | 33 of 35: 94.3% (81.4 to 98.4) |
| Diameter under 60" | 62 | 58 | 60: 96.8% (89.0 to 99.1) | 55 of 57 | 57 of 57 (over 93.7%) |
| 60" to 120" | 138 | 132 | 135: 97.8% (93.8 to 99.3) | 121 of 122 | 129 of 130: 99.2% (95.8 to 99.9) |
| Over 120" | 52 | 50 | 50: 96.2% (87.0 to 98.9) | 50 of 50 | 50 of 50 (over 92.9%) |
| z under 0.02 | 136 | 130 | 132: 97.1% (92.7 to 98.9) | 124 of 125 | 127 of 127 (over 97.1%) |
| z from 0.02 to 0.05 | 123 | 112 | 117: 95.1% (89.8 to 97.7) | 105 of 111 | 113 of 114: 99.1% (95.2 to 99.8) |
| z over 0.05 | 15 | 11 | 13: 86.7% (62.1 to 96.3) | 10 of 13 | 13 of 14: 92.9% (68.5 to 98.7) |

**Small and faint hosts are where it fails most, and Asiago has few.** ZTF and Rubin find many more of them. This does not show how
often it is right there, and expect fewer sure answers: a host that only image surveys list is never sure. The rule prefers a
known galaxy to an unknown entry at its edge, so a faint host seen behind the outskirts of a large galaxy will be missed. Supernovae
less than 3" from the centre were left out, and so are the ones that have no host in any archive.

### When a source fails

The rule of 0.6.1 was as sure as ever. On the development set, leaving sources out:

| Without | Right when sure, 0.6.1 | New rule |
|---|---|---|
| nothing | 223 of 236 | 231 of 234 |
| PGC | 183 of 200 | never sure |
| SGA | 196 of 219 | never sure |
| everything from VizieR | 153 of 179 | never sure |
| SIMBAD and NED | 222 of 234 | 227 of 230 |
| Legacy | 228 of 238 | 217 of 220 |
| GLADE+ | 218 of 231 | 221 of 224 |

During the recording, 13 positions of the test had a failed source. They were asked once more, and two were left without Legacy.

### Repeat it

```sh
python3 scripts/benchmark.py hosts dev.json dev.csv 1054 600
python3 scripts/benchmark.py hosts test.json test.csv 1987 720 dev.json
cargo run --release --example galaxies record test.csv galaxies.jsonl   # asks the archives, 30 to 40 minutes
cargo run --release --example galaxies rank test.csv galaxies.jsonl > new.jsonl   # add `leaks` or names of sources to leave them out
python3 scripts/benchmark.py compare test.json old.jsonl new.jsonl
```

`old.jsonl` comes from the same `rank` in commit `7962c4e`, which has the rule of 0.6.1 (its `leaks` does not know the numbers of GLADE+ yet). Any new rule needs a new test set: this one has been seen.

## Speed

A single lookup took 8 to 9 s in two tries; when SkyBoT fails and JPL has to answer, several minutes. The batch of 340, eight at a
time, took about an hour: JPL covered for SkyBoT, and it only takes one question at a time. Many positions of one image go faster: 40 in 45 to 99 s. The archives set the pace: only a few requests at a time go to each.

## What this does not show

- The objects are well known, and some of the sources took them from these same lists. It proves that Astrocrab asks, reads
  and decides well; it does not prove that the archives know everything.
- Except for the hosts, the samples are small: 30 of 30 still allows an error rate of up to 10%.
- There is no comparison with [Sherlock](https://github.com/thespacedoctor/sherlock), whose public service needs an account.
