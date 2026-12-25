# Unknown

`astrocrab unknown` answers "what is in this image that nobody explains?". It reads the [table](tables.md) that a program wrote after finding the objects of an
image, asks the archives about all of them, and shows what is left.

```console
$ astrocrab unknown objects.cat --image photo.fits --observatory I41
NOBODY HAS IT       1579            50.369096 +18.055963 ±0.30"  pixel 2784.0,2896.0
NOBODY HAS IT       593             50.964850 +18.648995 ±0.31"  pixel 749.4,811.7  flags: neighbours, blended, aperture-incomplete
...
  1185  explained           some source says what it is: 978 star, 181 galaxy, 13 variable, 11 solar-system, 2 active-nucleus
   718  only listed         it is in catalogues, and nobody says what it is
    91  doubtful            the sources disagree, or the match is marginal or ambiguous
     6  nobody has it       every essential source answered, and none has it (1 with flags)
     0  could not be known  an essential source did not answer
  2000  in all, in 136 requests and 37 s
Something that nobody has is not a discovery: ...
```

**Something that nobody has is not a discovery.** It can be an artefact of the image, a cosmic ray, a satellite, or something too faint for the
surveys. The six of this example, a real image of ZTF, are cosmic rays.

## What it needs

- The table, or `-` for the standard input. `--columns` if its names are not clear.
- **When** the image was taken: from `--image`, or `--date`. Without it, it stops: asteroids are the usual false alarm.
- **From where**: `--observatory`, the [IAU code](https://www.minorplanetcenter.net/iau/lists/ObsCodesF.html) of the place or of the nearest one. Seen from the centre
  of the Earth, a common asteroid is several arcseconds off, and would look like something nobody has. `500` is that centre, if you really want it.
- `--limit`: with more than 5,000 detections it stops before asking anything, and says how many requests it would take.

## Groups

Every detection ends in exactly one, given by the same verdict as in `look` and `batch`:

| Group | Verdict | |
|---|---|---|
| `explained` | `identified` | some source says what it is |
| `only_listed` | `listed` | it is in catalogues, and nobody says what it is |
| `doubtful` | `uncertain` | the sources disagree, or the match is marginal or ambiguous |
| `nobody_has_it` | `not_found` | every essential source answered, and none has it |
| `could_not_be_known` | `inconclusive` | nothing clear, and an essential source did not answer |

A source that is not essential can fail and the verdict is still `not_found`. But it could have it, so each detection says which ones did not answer (`unheard`), and the
summary counts them: ask about those again later.

The last two are shown one by one, and never mixed. The others are only counted; with `--json` each one has its line.

What the groups do not say:

- `explained` by a galaxy explains the light, not whether there is something new on top of it. One image cannot tell.
- A new object can fall by chance next to something faint that a survey has, and end up as `only_listed` or `doubtful`: see below how often.
- Nothing says that a known star has become brighter: only positions are compared.

## JSON

With `--json`, one object per line, each with `schema` (`astrocrab.unknown`), `version` (1) and `type`:

- `header`: `date`, `observatory`, `detections`, `not_asked` (rows without a usable position, with their `row`, `name` and `reason`) and `requests_expected` (`least`, `most`);
- `detection`, one for each, as soon as its answer is final and in no special order: `row`, `name`, `x`, `y`, `ra`, `dec`, `error_arcsec`, `flags`, `group`, `verdict`, `reason` and
  `kind`. Those of the last two groups also have `outcome`, the same whole answer that `batch` gives, and
  `unheard`;
- `summary`: `groups` (all five, they add up to `detections`), `explained_as`, `not_asked`, `nobody_has_it_with_flags`, `nobody_has_it_unheard`, `essential_unanswered`, `requests` and `seconds`.

If there is no `summary`, the run was cut: what is written is still good. The summary comes last because the answers are written as they come.

`error_arcsec` is never under 0.3": with the bare error of a centroid, known stars would look new.

It exits with 0 if every detection has its group, whatever it is, and 1 if it could not start or finish.

## How it asks

1. The sources with few objects in each square degree (SIMBAD, VSX, SkyBoT...), once for the whole image.
2. The deep ones (Gaia, NED, Pan-STARRS...), once for each piece of up to 20' across. What failed in the first step is asked again here, by pieces.
3. Those that only take one position at a time or send too much (ZTF DR24, Euclid, Legacy Surveys), only about what is still open. They identify nothing, and none is essential.

4. If something is still unexplained and some source did not answer about it, that source is asked once more at the end. Those come last.
   Not TNS nor the exoplanets, which are files copied here: a run downloads each one once, not again for 10 minutes if it fails, and TNS asks
   for its daily file at most every half hour. A failed download only counts if the copy is old (3 days for TNS, 30 for the exoplanets) or missing.

So whatever ends up in the last two groups has been asked to every source. The other groups can only differ from `batch` in one thing: `only_listed` can be `doubtful` there,
if one of the sources of the third step has two objects at that place.

## How well it does

Tried on 25 December 2026 with public science images of ZTF. Whatever was left was looked at by eye:

| Image | Detections | Left | What they were |
|---|---|---|---|
| Near the ecliptic (field 557, 2023-11-11) | 2,000 of SExtractor | 6 | cosmic rays |
| The same | 2,552 clumps of Gnuastro | 0, and 1 that could not be known | halo of a saturated star (NED was down) |
| Coma cluster (field 626, 2024-02-01) | 1,015 of SExtractor | 0 | |
| The same | 1,496 clumps of Gnuastro | 0, and 3 that could not be known | trails and halo of a saturated star (NED was down) |
| Milky Way (field 640, 2023-07-09) | all 29,502 of SExtractor | 1 | a cosmic ray |

- **Something new was found.** The Coma image has SN 2024ana, 14 days after its discovery: it comes out as a supernova. Taken out of the recorded answers of TNS, NED, SIMBAD and
  ALeRCE, it comes out as something nobody has, 11" from its galaxy.
- **About one in three would be missed.** Of 300 empty places at random, 207 (69%) came out as `nobody_has_it` near the ecliptic. In the Milky Way, 189 (63%). The rest had something
  faint of a survey within reach by chance, and ended up as `only_listed` or `doubtful`. On top of a galaxy that is catalogued, a new object ends up as `explained`.
- **Against `batch`**, with the same positions: of 300 detections, no difference. Of 100 empty places, both leave the same 66, and one is `only_listed` here and `doubtful` there.
  Of 40, one is `only_listed` here and `explained` there, because Gaia DR4 failed at that moment.

| Detections of the ecliptic image | `unknown` | `batch` |
|---|---|---|
| 40 | 118 requests, 52 s | 412 requests, 213 s |
| 300 | 408 requests, 42 s | 1,459 requests, 187 s |
| 2,000 | 136 and 153 requests, 37 and 100 s | not tried: over 4,000 to one archive alone |

In the first two rows, both asked TNS for the same file once for each detection (300 of the 408). That fault is fixed, and the third row does not have it.

The requests depend on the size of the image and on how many are left, not on how many detections there are. Each one left takes up to four more, so an image that is badly placed in the
sky, where nothing matches, is the worst case: that is what `--limit` is for.
In crowded fields the archives cut their answers and are asked by smaller pieces: the 29,502 detections of the Milky Way took 504 requests and 7 minutes. That is as far as it was tried.


A detector can call it directly: `unknown::run` takes the archives, the sources, a list of `table::Detection`, the date and the observatory, and hands over each answer.
