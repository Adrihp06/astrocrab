# Local transits

`astrocrab local transits` says which planets and candidates the copies on this computer list for a TESS star (TIC), and how a period and an
epoch compare with each of them. It uses no network, creates no file and changes none. **It gives evidence for whoever decides: it has no
verdict, and it never rules anything out.** `astrocrab local update` downloads the copies, whole: it sends no TIC, position or period.

```sh
astrocrab local update
astrocrab local transits --need toi=2026-12-24T00:00:00Z < signals.jsonl > answers.jsonl
```

Two tables of the NASA Exoplanet Archive have a copy: the **confirmed planets** (`planets`, table `ps`) and the **TESS objects of interest**
(`toi`), with their false positives and false alarms. There are no eclipsing binaries, other than the TOIs that ended up as false positives.

## Easy to misread

- **`listed` is not a match.** It says that the TIC has known objects. The matches are in `agree_in_period` and `agree_in_period_and_epoch`.
- **`absent` is not "no planet".** This copy does not list that TIC. 311 confirmed planets have no TIC (almost all found by microlensing):
  `objects_without_tic` counts them, and only a position finds them.
- **Agreeing with a `FP` or `FA` is agreeing with something that is not a planet.** Always look at `disposition`.
- **One planet can be in both sources**, as `WASP-95 b` and as `105.01`. They are two entries, not two planets.
- **`agrees` is within the tolerance**, not within the errors: with good ephemerides, an `agrees` can have many `sigmas`. Look at them.
- **The epoch of a harmonic whose period `differs` means little.** It is given, but only both together count for the lists.
- **`undecided` is not a weak match.** The data can say neither yes nor no.
- **A new TOI takes time to arrive.** The archive renews that table about once a week: `newest_row` tells how recent its content is, and
  `until` only when it was downloaded.

## What goes in

One JSON object per line, in the standard input. A field with another name is an error. `null` is the same as nothing.

| Field | |
|---|---|
| `id` | text, given back as it is. It can be repeated |
| `tic` | a whole number, not text |
| `period_days`, `period_error_days` | optional, 0.01 to 100,000 days |
| `epoch`, `epoch_system`, `epoch_error_days` | optional: the middle of a transit. **Without its system it is refused** |
| `duration_hours`, `duration_error_hours` | optional. Only the difference is given: it decides nothing |
| `ra`, `dec`, `radius_arcsec` | optional, J2000 degrees: also look for neighbours. 63" by default (three TESS pixels), up to 7200" |

Errors are 1 sigma and over zero: leave out the ones you do not have. A transit longer than the period is refused.

| `epoch_system` | `shift_days` | `system_error_days` |
|---|---|---|
| `BJD_TDB`, `BTJD` (BJD_TDB - 2457000) | 0 | 0 |
| `BJD_UTC` | TDB - UTC, 69.184 s since 2017 | 0 |
| `HJD_TDB` | 0 | 4 s: the Sun is not the barycentre |
| `HJD_UTC` | TDB - UTC | 4 s |
| `JD_UTC` | TDB - UTC | 503 s: light takes that long, and it was not corrected |
| `BJD` | 0 | TDB - UTC: it could be either |
| `HJD` | 0 | the same and 4 s |
| `JD` | 0 | the same and 503 s |

As a JSON number, a BJD is good to 20 microseconds; a BTJD is better. A date that its system cannot have, such as a BTJD of 2459000, is refused. The archive writes the systems in many ways (`BJD-TDB`, `BJD/TDB`,
`UTC-BJD`...) and most rows only say `BJD`: they are read by the same table, and nothing or an unknown name counts as `JD`. The table of TOIs
is `BJD` in its documentation, so those get 69 s of doubt too, though TESS works in TDB. `system_error_days` is the most that it can be
wrong, and it is added in quadrature as if it were 1 sigma, so it is a generous error.

## What comes out

First a header, always, and then **one line for each line read, in the same order**, blank and wrong ones included. All carry `schema`
(`astrocrab.local-transits`), `version` (1) and `type` (`header` or `result`). New fields can appear within a version.

The header (cut):

```json
{"type":"header","snapshot":"1f99cc6676062cba","utc":"2026-12-24T23:00:36Z","scope":"Only the confirmed planets and...",
 "thresholds":{"period_tolerance":0.005,"epoch_tolerance_days":0.05,"epoch_tolerance_phase":0.05,"sigmas":3.0,
  "assumed_period_error":0.0001,"assumed_epoch_error_days":0.01},
 "sources":{"planets":{"status_if_not_listed":"absent","problems":[],"until":"2026-12-24T23:00:29Z","newest_row":"2026-12-17",
   "required_until":null,"stale_after_hours":720,"rows":33473,"objects":6488,"objects_without_tic":311,
   "local_match_exoplanets":{"until":"2026-12-24T23:00:29Z","planets_missing_here":0},"fingerprint":"transits1-sha256:fed5..."},
  "toi":{}}}
```

`snapshot` is made from `thresholds` and `sources`, and each result carries it. `fingerprint` changes if any row does.

For `{"id":"a","tic":144065872,"period_days":4.3693338,"period_error_days":0.0001,"epoch":1553.712,"epoch_system":"BTJD","epoch_error_days":0.002}`
(cut: only one source and one of the three harmonics):

```json
{"schema":"astrocrab.local-transits","version":1,"type":"result","snapshot":"1f99cc6676062cba","line":1,"id":"a","error":null,
 "request":{"tic":144065872,"period":{},"epoch":{"value":1553.712,"system":"BTJD","bjd_tdb":2458553.712,"btjd":1553.712,"shift_days":0.0,
  "system_error_days":0.0,"error_up_days":0.002,"error_low_days":0.002,"limit":0},"notes":[]},
 "sources":{"planets":{"status":"listed","problems":[],"listed":["WASP-95 b"],"agree_in_period":["WASP-95 b"],
  "agree_in_period_and_epoch":["WASP-95 b"],"undecided":[],"objects":[{"source":"planets","key":"WASP-95 b","tic":144065872,
   "disposition":{"code":"CONFIRMED","meaning":"confirmed planet"},"reference":"Kokori et al. 2023","default_solution":false,
   "period":{"days":2.18466642,"error_up_days":3.1e-7,"error_low_days":3.1e-7,"limit":0},
   "epoch":{"value":"2458553.71115800","system":"BJD-TDB","btjd":1553.711158},"notes":[],
   "comparison":[{"harmonic":"2P","observed_over_catalogue":2.0,
    "period":{"result":"agrees","relative_difference":2.2e-7,"relative_error":2.3e-5,"sigmas":0.01},
    "epoch":{"result":"agrees","difference_days":0.00084,"error_days":0.002,"sigmas":0.42,"tolerance_days":0.05,"cycles":0.0,
     "step_days":2.18466642,"folded_with":"catalogue_period","phase_lost":false,"half":"same"}}],
   "other_solutions":{"count":7,"agree_in_period":7,"agree_in_period_and_epoch":6}}],"neighbours":null}}}
```

- **Three lists that are never the same thing**, all with the `key` of each object: `listed` (this TIC has it), `agree_in_period` (at some
  harmonic) and `agree_in_period_and_epoch` (both at the same harmonic). And `undecided`: at some harmonic nothing speaks against it, but
  something is missing or too uncertain. An object can be in `agree_in_period` and in `undecided`.
- `objects` has **all** the objects of that TIC, by key, with or without a period, whatever their disposition.
- `disposition`: `CONFIRMED` in `planets`; `PC`, `CP`, `KP`, `APC`, `FP`, `FA` or `null` in `toi`, as the archive has them.
  `controversial`, `transits` and `timing_variations` (its transits do not keep time) are the flags of `ps`.
- `epoch.value` is the original, as text. An `error` that is `null` was not given. `limit` is 1 for an upper limit and -1 for a lower one:
  a limit is shown and not compared. In `toi`, `published` is when the TOI was created.
- `notes`: `period_missing`, `period_is_a_limit`, `period_error_assumed`, `epoch_missing`, `epoch_is_a_limit`, `epoch_error_assumed`,
  `epoch_system_not_exact`, `epoch_is_not_a_julian_date`.
- `neighbours`: known objects of **other** TICs within the radius, the nearest first, with the same comparison, and never in the lists. A
  TESS pixel is about 21", so the signal of one star shows in another. `null` if no position was given. With `"tic": null` it may well be
  the same star. Being empty only means that these copies have nothing there: they know nothing of the other stars around.

### Which solution is shown

`ps` has one row for each planet and paper. `pscomppars` has one for each planet, but it takes each number from wherever it is: in 780 of its
5,172 planets with a period and an epoch, they come from different papers (December 2026). An epoch only makes sense with its own period, so
the copy is of `ps`: the default row of each planet and every row that has both. The one shown is the default one if it has both, or else the
latest confirmed one that has them. `reference`, `default_solution` and `solution` tell which. The rest are compared too, and counted in `other_solutions`: if
they disagree with the one shown, the papers do not agree.

## The comparison

Harmonics are the observed period over the one of the catalogue: `P`, `P/2` and `2P`. The usual searches fall on them. `P/3` and `3P` are not
tried: each harmonic is one more chance of a coincidence.

- **Period**: `relative_difference` is observed / (catalogue x ratio) - 1.
- **Epoch**: the last transit is expected at the epoch of the catalogue plus a whole number of steps. The step is the period of the catalogue, or half
  of it at `P/2`. `difference_days` is observed minus the nearest expected one, and `cycles` the periods between them.
- **Error**: both epochs, with the doubt of their time systems, and the error of the period times the cycles, in quadrature. If the
  errors are not symmetric, the one on the side of the difference is used.
- **`half`**: at `P/2`, half of the observed transits fall between two of the catalogue: `other` if this epoch does. At `2P` only one of
  every two transits of the catalogue was seen: `same` or `other` tells which ones. Both agree.
- **Without the period of the catalogue** (single transits), the epochs are folded with the observed one: see `folded_with`. Without either,
  they are compared as they are. In both cases the object can only be `undecided`.

| `result` | |
|---|---|
| `agrees` | the difference is within the tolerance, and so is its error |
| `differs` | the difference is over the tolerance and over `sigmas` errors |
| `undetermined` | anything else: the errors are too large to say |

If `sigmas` errors cover half a step, any epoch would do: `phase_lost` is true, and the epoch is `undetermined`, neither a match nor a mismatch.

| Threshold | | Option |
|---|---|---|
| Period | 0.5% | `--period-tolerance` |
| Epoch | 0.05 days, and at most 0.05 of the step | `--epoch-tolerance-days`, `--epoch-tolerance-phase` |
| Sigmas | 3 | `--sigmas` |
| Error of a period without one | 0.0001 of the period | `--assumed-period-error` |
| Error of an epoch without one | 0.01 days | `--assumed-epoch-error-days` |

The assumed errors are larger than those of 86% to 98% of the rows that do have one, depending on the table. An error of exactly zero counts as none.

### Against the rule of Yozora

Its `recover` (0.5%, 0.05 days, the same three harmonics and the same steps) uses no errors. With its thresholds and no errors, both give the same in
200,000 made-up cases. With errors they part in these ways, all on purpose:

- After many cycles, a small error in the period moves the transit over 0.05 days: it says no, and here it is `undetermined`.
- The error is larger than the tolerance, or covers the whole period: it can say yes by chance, and here it is `undetermined`.
- Below one day, 0.05 days is a large part of the period: at 0.1 days everything agrees. Here the limit is 0.05 of the step.
- It takes 2457000 away from any epoch, and leaves out the TOIs without a period or an epoch. Here they are shown.

## Status

For each source, never merged. The first that applies:

| Status | When | `problems` |
|---|---|---|
| `error` | the line is wrong: nothing was searched | `bad_request` |
| `listed` | the TIC has at least one object, **whatever the state of the copy** | those of the copy |
| `error` | there is no copy, or it says that it ends in the future | `no_copy`, `cutoff_in_the_future` |
| `stale` | the copy is more than 30 days old | `stale` |
| `incomplete` | the exoplanets of `local match` are newer than this copy, or it does not reach `--need` | `out_of_step`, `before_required_cutoff` |
| `absent` | none of the above | always empty |

`out_of_step` is only for `planets`. Older versions of Astrocrab renew the list of exoplanets that both share and do not know of these
tables; `look` and `find` do the same today. `planets_missing_here` counts the planets of that list that this one lacks. `astrocrab local update` puts both in step.
A base from an older version has no such tables: the status is `error` with `no_copy`, and `local match` works as always.

## Exit code

As in [local match](local-match.md): 0 if every line has its answer, 1 if the base cannot be read, 2 if the arguments are wrong. `update`
exits with 3 if some download failed, and then the previous copy stays. Each table is asked for when its copy is 3 days old, 14 MB in all, and
`planets` also when it is `out_of_step`.
