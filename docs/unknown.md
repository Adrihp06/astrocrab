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
```

**Something that nobody has is not a discovery.** It can be an artefact of the image, a cosmic ray, a satellite, or something too faint for the
surveys. The six of this example, a real image of ZTF, are cosmic rays.

## What it needs

- The table, or `-` for the standard input. `--columns` if its names are not clear.
- **When** the image was taken: from `--image`, or `--date`. Without it, it stops: asteroids are the usual false alarm.
- **From where**: `--observatory`, the [IAU code](https://www.minorplanetcenter.net/iau/lists/ObsCodesF.html) of the place or of the nearest one. Seen from the centre
  of the Earth, a common asteroid is several arcseconds off, and would look like something nobody has. `500` is that centre, if you really want it.
- `--limit`: with more than 2,000 detections it stops before asking anything, and says how many requests it would take.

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

So whatever ends up in the last two groups has been asked to every source. The other groups can only differ from `batch` in one thing: `only_listed` can be `doubtful` there,
if one of the sources of the third step has two objects at that place.

TESTED_HERE

A detector can call it directly: `unknown::run` takes the archives, the sources, a list of `table::Detection`, the date and the observatory, and hands over each answer.
