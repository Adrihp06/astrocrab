# Local match

`astrocrab local match` compares many positions with the copies kept on this computer. It uses no network, creates no file and changes none.
`astrocrab local update` is the one that downloads. It sends no position.

Only **TNS** (`tns`) and the **confirmed exoplanets** of the NASA Exoplanet Archive (`exoplanets`) have a copy. `absent` says nothing about
any other catalogue: Gaia, SIMBAD, variable stars, asteroids...

```sh
astrocrab local update
astrocrab local match --need tns=2026-12-24T11:00:00Z < positions.jsonl > answers.jsonl
```

## What goes in

One JSON object per line, in the standard input:

| Field | |
|---|---|
| `id` | text, given back as it is. It can be repeated |
| `ra`, `dec` | degrees (J2000), 0 to 360 and -90 to 90 |
| `error_arcsec` | optional, 1 sigma, 0.01 to 60. 1 by default. It only serves to choose the radius |
| `radius_arcsec` | optional, over 0 and up to 7200, the edge included. By default 30, or `5 * hypot(error, 2) + 1` if that is wider |

A field with another name is an error, so that a slip does not go unnoticed.

## What comes out

First a header, always, and then **one line for each line read, in the same order**, blank and wrong ones included. All carry
`schema` (`astrocrab.local-match`), `version` (1) and `type` (`header` or `result`). New fields can appear within a version.

The header (cut):

```json
{"type":"header","snapshot":"7f7e926b571bcd2a","astrocrab":"0.6.0","utc":"2026-12-24T15:13:42Z","scope":"Only TNS and...",
 "sources":{"tns":{"status_without_match":"incomplete","problems":["hourly_gap"],"until":"2026-12-22T00:00:00Z",
  "hour":"2026-12-23T01:00:00Z","gaps":[{"from":"2026-12-22T00:00:00Z","to":"2026-12-23T00:00:00Z"}],"required_until":null,
  "stale_after_hours":72,"rows":217639,"fingerprint":"rows1-sha256:0bd2..."},"exoplanets":{}}}
```

- `until`: the copy is complete up to here (`tns_until` in the base). For exoplanets, when the table was downloaded.
- `hour`: the end of the last hour held (`tns_hour`). Only for TNS.
- `gaps`: where hours are missing between both. No hour inside is guaranteed, though some may be there.
- `status_without_match`: what a position without matches gets.
- `fingerprint`: SHA-256 of the rows of that source. It changes if any of them does. The cutoffs are not in it.
- `snapshot`: made from everything under `sources`. Each result carries it: that is the link to its header.

A result:

```json
{"schema":"astrocrab.local-match","version":1,"type":"result","snapshot":"7f7e926b571bcd2a","line":1,"id":"a","error":null,
 "radius_arcsec":30.0,"sources":{
  "exoplanets":{"status":"absent","problems":[],"matches":[]},
  "tns":{"status":"found","problems":[],"matches":[{"source":"tns","key":"129698","name":"SN 2023ixf","class":"SN II",
   "kind":"supernova","discovery_date":"2023-05-19 17:27:15.000","position":{"ra":210.910674637,"dec":54.3116510708},
   "separation_arcsec":0.0104736}]}}}
```

- `line` counts from 1. `error` says what is wrong with the line; `id` is `null` if it could not be read.
- `matches` has **every** object within the radius, by separation and then by key. More than one means that the position is ambiguous:
  nothing is chosen, and there is no verdict and no host galaxy.
- `discovery_date` is when the object was **discovered**, not when TNS published it: do not use it as "known at that time";
  for that there is [`--known-at`](known-at.md). For
  exoplanets it is only a year.
- Positions are those of the catalogue, without proper motion: the planets of a very fast star can be out of the radius.

## Status

For each source, never merged. The first that applies:

| Status | When | `problems` |
|---|---|---|
| `error` | the line is wrong: nothing was searched | `bad_request` |
| `found` | there is at least one match, **whatever the state of the copy** | those of the copy |
| `error` | there is no copy of this source, or it says that it ends in the future | `no_copy`, `cutoff_in_the_future` |
| `stale` | the copy ends more than 72 hours ago (TNS) or 30 days ago (exoplanets) | `stale` |
| `incomplete` | hours are missing, or it does not reach the `--need` of the caller | `hourly_gap`, `before_required_cutoff` |
| `absent` | none of the above | always empty |

`problems` has all that apply, not only the one that decides, and it also goes with `found`: a match in an old copy is `found` with `["stale"]`.
`absent` means "not listed up to `until`", not "up to now".

## Exit code

`match`: 0 if every line has its answer, even if some are wrong; 1 if there is no base, it is damaged or it cannot be read (the reason goes to the
standard error, and nothing to the output), or if reading or writing fails halfway; 2 if the arguments are wrong. The state of the copies is
judged once, at the `utc` of the header: use a new run for each batch.

`update`: 0 if nothing failed, 3 if some download did. TNS is asked for the daily file at most every 30 minutes, and exoplanets every 3 days.
An hourly file that is not out yet is not a failure: look at `until`, or use `--need`.
