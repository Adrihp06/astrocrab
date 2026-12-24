# What TNS had at a past moment

`astrocrab local match --known-at` answers, offline and without writing: **which TNS objects near this position had TNS already received by
time T?** It is for looking back without letting anything in from the future. It only knows TNS. The rest is as in [local match](local-match.md).

```sh
astrocrab local update                                # from now on, it also keeps versions
astrocrab local load-tns tns_public_objects.csv.zip   # optional: an old daily file, .csv.zip or .csv
astrocrab local match --known-at 2026-12-21T00:00:00Z < positions.jsonl
astrocrab local match --known-at each < positions.jsonl     # every line brings its own `known_at`
```

## The moment

- A date with its zone (`Z` or `+02:00`); without a zone it is refused. TNS writes its times in UTC.
- **The edge is included**: an object received at exactly T matches. TNS writes whole seconds, and so T counts without its fraction.
- With a date in the option, a line can still bring its own `known_at`, which wins. With `each`, a line without it is an error. `null` is
  always an error, and so is `known_at` in a line without the option: a lost date never becomes a question about today.
- What counts is `time_received`, never `discoverydate`: AT 2026apgk was discovered on 2026-01-17 and received on 2026-12-22.
- **Received is not public.** Of the 59,112 objects received since 2025, 7% were created in TNS over a minute later, 24 over ten minutes
  and 5 over an hour. See `listed`.

## What comes out

The same lines as always, `version` 1, with one more field: `known_at`. In these lines `sources` never has matches: `tns` says `error` with
`see_known_at`, and `exoplanets`, which has no such date, `error` with `no_past`. So a reader that does not know `known_at` sees an error, and not
the present.

```json
{"type":"result","line":1,"id":"a","error":null,"radius_arcsec":30.0,
 "sources":{"exoplanets":{"status":"error","problems":["no_past"],"matches":[]},
            "tns":{"status":"error","problems":["see_known_at"],"matches":[]}},
 "known_at":{"time":"2026-12-24T12:30:00Z","status":"found","problems":[],"versions":"continuous",
  "versions_as_of":"2026-12-24T12:00:00Z","undated":[],"matches":[
   {"key":"129698","time_received":"2023-05-19T21:42:21Z","listed":"listed",
    "known":{"as_of":"2026-12-24T12:00:00Z","name":"SN 2023ixf","class":"SN II","kind":"supernova",
     "position":{"ra":210.910674637,"dec":54.3116510708},"separation_arcsec":0.0104736,"redshift":0.0008,
     "internal_names":["ZTF23aaklqou","PS23dij"],"reporting_group":null,"source_group":null,
     "discovery_date":"2023-05-19 17:27:15.000","creation_date":"2023-05-19 21:42:21",
     "last_modified":"2026-08-31 16:31:37"},
    "not_known_then":null}]}}
```

Everything that can change in time is inside one of two boxes, and exactly one of them is filled:

- `known`: a file that ends at or before T had it so. `as_of` is the last moment, up to T, when it was seen so. It may have changed between
  `as_of` and T.
- `not_known_then`: there is no version from that time. These are the values of the first version **after** T, seen at `as_of`. **They are from
  the future**: the class, the `SN` of the name, the aliases, the redshift and the position may all be later than T. The match itself also
  leans on that later position, because there is no other.

`listed` says whether the files up to T had the object: `listed`; `withdrawn` (it was in one and then no longer; `known` has its last version);
`not_yet_listed` (TNS had received it, but the files did not show it yet); or `unknown` (nothing to tell it by, as before the first copy). All of them
match, since all had been received.

`matches` goes by separation and then by key. An object whose `time_received` is missing or cannot be read never matches: it is in
`undated`, with its original text.

## Status

The first that applies. `problems` has all that apply, and also goes with `found`.

| Status | When | `problems` |
|---|---|---|
| `error` | the line is wrong | `bad_request` |
| `found` | there is at least one match | those below |
| `error` | there is no whole file in the history, or it says that it ends in the future | `no_copy`, `cutoff_in_the_future` |
| `incomplete` | an older astrocrab changed the present copy and the history did not hear of it | `out_of_step` |
| `incomplete` | the history does not reach the `--need tns=` of the caller | `before_required_cutoff` |
| `incomplete` | T is at or after the end of the history; if there are later hours after a hole, also the second | `known_at_after_cutoff`, `hourly_gap` |
| `incomplete` | T is within the last hour of the history | `near_cutoff` |
| `incomplete` | there is an object without a readable date in the circle | `undated_object` |
| `absent` | none of the above | always empty |

There is no `stale`: a file has everything that TNS received before it ends and still lists, so its age does not matter for a T that it
covers. What matters is whether it reaches T, and that is always checked. The last hour is left out because some of what was received then
may not have been shown yet.

`absent` means: of what TNS listed at the end of the history, or in any earlier file held here, nothing in the circle had been received by T. It cannot see
**what was withdrawn before the first copy**, nor what TNS has not made public yet.

## How far it reaches

Presence and versions are two different things. The header has both, under `known_at`:

```json
"known_at":{"time":"2026-12-20T12:00:00Z","problems":[],"until":"2026-12-24T22:00:00Z","presence_before":"2026-12-24T21:00:00Z",
 "versions_within":[{"from":"2026-12-20T00:00:00Z","to":"2026-12-20T00:00:00Z"},{"from":"2026-12-24T00:00:00Z","to":"2026-12-24T22:00:00Z"}],
 "hour":"2026-12-24T22:00:00Z","required_until":null,"objects":217846,"versions":434474,"undated":0,"fingerprint":"history1-sha256:..."}
```

- **Presence** is reliable for any T before `presence_before`, one hour before `until`, also long before the first copy.
- **Class, name, position, aliases and redshift** are reliable only within `versions_within`, up to the last file (an hour at most). In each answer,
  `versions` is `continuous` inside one of those stretches, `gap` between or after them, `before_first_copy` or `no_copy`, and
  `versions_as_of` is the last moment up to T when every object was looked at.
- A gap in presence closes when the next daily file arrives. A gap in versions never does: hourly files are only there for a day. A computer that
  does not update at night has one each day.

## What is kept

`local update` fills three tables in the same transaction as the usual copy: `tns_copy` (each file: its end, and when this computer first saw it),
`tns_state` (each different version) and `tns_seen` (from when each object had each one; without a state, it was gone from the daily
file). Nothing is deleted or changed. A version counts from the end of the file that brought it, or from its `lastmodified` if that is later.

It started at 41 MB for 217,872 versions. Some 340 objects a day are new or change, about 25 MB a year.

An older astrocrab can use the same base. It leaves these tables alone, and then the history says `out_of_step` until this version runs
`local update`, which downloads the daily file again if the history is behind.

### An old daily file

`local load-tns FILE` adds it to the history, and never to the present copy. It can be older than everything held (it becomes the first version), in between or
newer: the order of loading does not change the answers. A file that ends in the future, has fewer than 200,000 objects or lacks over 1% of what the files
around it have is refused whole. On its own, over a base of an older astrocrab, it gives `out_of_step`: run `local update` too.

## Fingerprint

`rows1-sha256` of the present copy does not change. `history1-sha256` is the SHA-256 of: each stretch of `versions_within` (start and end); and then,
by key, the key and each of its entries by moment: the moment, one byte (1 with a state, 0 without) and, with a state, the
texts name, class, redshift, internal names, reporting group, source group, discovery, received, created and modified, and then `ra` and `dec`. Moments are
signed 64-bit seconds since 1970; each text goes after its length in 64 bits; everything is little endian. When this computer saw each file is not in it.
The same files loaded in another order can give another fingerprint with the same answers.
