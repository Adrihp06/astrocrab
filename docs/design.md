# Design

Given a position in the sky, its error and a date, Astrocrab says whether the object is listed in the public
astronomical sources, what it is, and which sources could not be asked. It should run for years without
care, so each source checks itself, and a fault can never look like "not found".

The name joins astro and the crab: Ferris, the mascot of Rust, and the Crab Nebula, first entry of Messier's
catalogue and what is left of the supernova of 1054.

## Rules

1. An error, an unreadable, cut or unexpected answer, or an HTML page with code 200 is a failure, never zero results.
2. Each source ends in one status: `match`, `empty`, `not_covered`, `failed` or `quarantined`.
3. Servers only get the position, the radius and, for asteroids, the date and the observatory code (plus the name in `find`). Never
   anything about the user or the candidate. The User-Agent is the program name and version.
4. Every active source is always asked. A match does not stop the others. The only exception is a backup (`backup_of`):
   it is asked when its main source fails or takes over 20 s.
5. A galaxy does not rule a supernova out.
6. Built-in sources use HTTPS. Bounded size, time and redirects. Queries only carry numbers formatted by the
   program. Registry addresses are third-party data: private networks are never reached. No `unsafe`.
7. Tests are not loosened to pass. A catalogue that really changes is a warning.
8. Do not work around a site that blocks us.

## Facts learned (2026-12-23)

- VizieR: an empty result is a table with columns and no data; a missing table is an error. It rejects
  coordinates without decimals ("150 +40"). One request can name several catalogues: four
  take as long as one, thirteen take twice that. Missing or odd parts of a shared answer are asked again on their own.
- VizieR mirrors come and go (Strasbourg was down for days). Each request goes to the one expected to answer first.
- SkyBoT says "nothing here" with an empty 204. An empty 200 is a fault. It takes 2 to 90 s for no visible reason. In small circles (0.1 degrees or less) it silently leaves out asteroids that it lists in wide ones, so it is always asked for 0.5 degrees.
- The TNS daily file ends when the day in its first line starts, and can be late. Hourly files only exist for the
  current day. An hour without reports has its date and nothing else.
- The NASA Exoplanet Archive blocks cone queries: the whole table is downloaded instead.
- NED mixes in absorption lines (`AbLS`) at the position of the quasar behind them.
- NED gives `V*` to some supernovae (SN 2015ap): a name like "SN 2015ap" says more than the type.
- Gaia: parallax and motion both above 5 times their errors mean a star. Below that, nothing is claimed.
- SIMBAD's error column is `coo_err_maj`. Its Harvard mirror goes silent at times.
- Many registered examples are too narrow to contain anything, so an empty one is retried ten times wider.
- Old services (MAST) announce an external DTD: it is dropped, never fetched. Entities are refused.
- Repeated detections (XMM has 70 of 3C 273) become one record.
- IRSA answers a cone through `SCS?table=` in one second; the same query through its TAP takes 20 to 60.
- A server that fails three times in a row is left alone for five minutes. Only `check` insists.
- MAST says OVERFLOW even with one row. In the sweep, a cut answer keeps what it brought and never counts as empty.
- NOIRLab's position service works for tables the registry does not list (`/scs/ls_dr10/tractor`); its TAP does not answer.
- `gsss.stsci.edu` sends rows with one cell more than its header: refused (its catalogues are in VizieR too).
- An outage quarantines a source after three failed checks in a row over at least 24 hours.
- Some resolvers fail for names that exist (`archive.cefca.es`): 1.1.1.1 is the second option.
- 3C 273 is `QSO` in NED, `BLL` in SIMBAD, `AGN` in VSX.

- JPL's small-body identification takes 40 to 120 s and wants one request at a time. It searches in a box, whose width in right
  ascension is in coordinate degrees.
- VizieR takes as long for a circle of 8' as for a point (about 5 s). IRSA's cone sends every column: 22 MB for that circle, so
  ZTF and Euclid are asked one position at a time (`one_by_one`).
- Coverage maps answer for a whole field too (`intersect=enclosed`). Only maps whose edge crosses it are asked for each position.
- CDS took its SIMBAD and VizieR servers offline after a security incident; its [notice](https://cds.unistra.fr/) names the mirrors in Harvard and
  South Africa. A 404 of the main server hid behind the timeout of a mirror for a day: now every address that fails is named.

## Failures and the log

- Every request notes itself in the diary of whoever makes it (`trace.rs`, a task-local value): server, result, HTTP code, size,
  time and queue. So no failure can be dropped on the way, not even those of shared requests, mirrors or coverage maps.
- Only the server is noted, never the address: the rest of it carries the position.
- A failure has a code, an explanation, some advice and a cost. If several addresses fail for different reasons, a lasting one
  (unreadable, refused, bad certificate) is told before a passing one (timeout). A server left alone keeps its original cause.
- The `log` table has one row for each source and lookup (or field), for 90 days. `failing_since` comes from it. It does not
  decide the quarantine: only checks with known objects do.
- When at least three servers were tried and none could be reached, the fault is ours: nothing is logged and no server is marked as failing.
- In JSON, `attempts` appears only if something went wrong, so that clean answers stay small.

## Local match

The contract is in [local-match.md](local-match.md). Why it is so:

- `main` runs it before the engine and the async runtime exist, so there is nothing that could open a connection.
- SQLite wants to create `-wal` and `-shm` even to read a base in WAL mode, and fails in a folder it cannot write. With nothing in the
  log the base is a plain file: it is opened as `immutable`, and read again if its size or time changed meanwhile, or if a log appeared.
  With data in the log it is opened with `readonly_shm`: SQLite gives a consistent view and still writes nothing.
- The rows are read whole and sorted by declination in memory. The fingerprint needs them all anyway, nothing is answered before the
  snapshot is known to be good, and no lock is held while the answers are written.
- The fingerprint is computed at each query (it is part of the half second), so bases of older versions have one too, and it
  tells what was really read, not what somebody noted down when updating.
- The base does not note which hours it holds, only the last one. The hours of a day are added in order from midnight, so the gap ends at
  the midnight before the last hour. If the daily file is late for several days, some hours inside that gap may be there.

## Known at

The contract is in [known-at.md](known-at.md). Why it is so:

- The file of TNS has only the present of each object, so every version is kept from the first copy on. `local` keeps its shape, because older
  versions of the program write in it by position; what is new goes in other tables.
- The history says by itself how far it reaches (`tns_copy`). `tns_history` in `meta` holds the cutoffs and the fingerprint of the present copy that
  goes with it: if they differ, somebody else changed the copy.
- A file loaded late can fall between two others. The later one noted only its changes, so for each object that the new file changes, the state that
  the later one confirmed is written down too. Hourly files note every object they list, changed or not, for the same reason.
- `lastmodified` could prove that some present values are old, but nobody promises that it moves with every change. It is only given, and never
  used to call something known.

## Local transits

The contract is in [local-transits.md](local-transits.md). Why it is so:

- Its rows are in tables of their own. Older versions write whole rows in `local`, so that table can never change.
- Epochs are kept as text, and the whole days are taken apart before reading the fraction. Against exact decimals
  ([script](../scripts/transits_exact.py)) the differences are right to 1e-12 days.
- The archive says that `TIC` is a name (`TIC 158561566`) in `ps` and a number in `toi`, and writes the time system in 14 ways, or not at all.
- The minimum number of rows for `ps` counts planets, because one planet can have over 30 rows.

## Fields and partial results

Positions of a batch within 8' and with the same date and observatory form a field. Each source gets one circle that holds them all,
and each position takes its part, with the radius it would have asked for alone. A circle with over 10,000 objects is split
in two, again and again; a position left alone is asked as in `look`.

A partial result is a normal one where some sources are `pending`. A pending source counts as unanswered, so it can
never end in `not_found`, and no host is called sure until the end.

## Tables and unknown

The contracts are in [tables.md](tables.md) and [unknown.md](unknown.md). Why they are so:

- The formats come from the manuals of SExtractor (Bertin & Arnouts 1996, A&AS 117, 393) and Gnuastro (Akhlaghi & Ichikawa 2015, ApJS 220, 1; Akhlaghi 2019,
  arXiv:1909.11230), from the FITS standard (Pence et al. 2010, A&A 524, A42) and from running the programs. Both are GPL: nobody looked at their code.
- Gnuastro takes exactly the characters that the header says for a column of text, spaces included.
- An error without a unit stops everything. The other way out, 1" for all, would be a guess too.
- The stages rest on two facts of each source, written in its file: whether it can say what something is, and whether one answer can hold a whole image. A source that is
  essential, or that identifies, is asked about everything. A test compares the stages with everybody at once, with made-up skies and failures.
- Coverage maps change no verdict, so they are only asked about what is shown.
- In the Coma cluster the Legacy Surveys sent over 8 MB for each piece, so they are asked last (`heavy`).
- TNS was asked for its newest file once for each position, 300 times for 300. Now it is asked once in each run, and again after ten minutes.

## FITS

[crabfits](../crabfits) handles FITS input. Reading the header of a plain
file leaves the image on disk. A tile-compressed image can be read by region.
External gzip must be decoded in full to address individual HDUs. Commands
that need both the header and the pixels share the open input. The [reader
study](reader-latency.md) tests these paths independently of detection.

The sky conversion agrees with Astropy within 0.0001" on the ZTF (TPV),
Pan-STARRS and SDSS fields tested and on synthetic SIP examples. The library
also handles SIN projections such as WISE. Dates for catalogue requests
need a time of day. [Archive clocks](doctor.md) can provide an exposure
midpoint for tracking without supplying a time for a ground-based query.

HCOMPRESS follows CFITSIO's arithmetic with a different traversal order.
The bit reader can look ahead through zero padding. Its final bounds check
rejects input if the decoder consumed any of that padding.

## Detect

What it does, how well and how fast: [detect](detect.md). It is a program apart from the rest: no network, no database, no async. The method comes from papers and from
running other programs, never from their code: Gnuastro and SExtractor are GPL, and this is MIT.

- **Zones and strips.** The sky is measured by zones, and the image is filtered and cut into sources by strips of 128 rows that are joined later. The strips are always the same, whatever the
  number of threads, and so is the result.
- **Measured in the image, not assumed**: the width of the stars, the light their window misses and the noise of a sum. The noise per pixel is not enough: in a
  resampled image the noise of neighbours goes together, and errors from it alone would be two or three times too small.
- **What did not work.** A window as narrow as under-sampled stars gave positions that depended on where in the pixel they fell. Splitting on the filtered image lost close pairs. One mark for all the
  connected pixels marked hundreds of good sources next to a saturated star.
- **For another day**: fitting all the stars of a crowded field at once, and the sky under large galaxies.

Papers: Bertin & Arnouts 1996 (A&AS 117, 393), sky and thresholds; Labbé et al. 2003 (AJ 125, 1107), noise of sums; Akhlaghi & Ichikawa 2015
(ApJS 220, 1) and Akhlaghi 2019 (arXiv:1909.11230), growing from the top and false detections counted in the noise itself; Bernstein & Jarvis 2002 (AJ 123, 583), moments; Kron 1980 (ApJS 43, 305), flux of galaxies.

## Chance

`chance` is `1 - exp(-n (r/R)^2)`: `n` distinct objects of the same source within `R` (its search radius), and `r` the separation, or the
error of both positions if it is larger. For a source that classifies, only objects of the same type count: NED lists everything there
is in M101, and that says nothing about how rare a supernova is. `n` includes the match itself, so a lonely one gets a
limit and not a zero. It costs no extra request.

## Host galaxy

Every galaxy that any source returns competes. Its distance to the light is divided by the radius of its ellipse in that
direction (directional light radius, Sullivan et al. 2006). The smallest wins, up to 3 radii. Entries within 20% of the
radius of a larger one are the same galaxy.

Surveys break large galaxies into pieces, and those are left out:

- entries over three times smaller than a galaxy, inside its ellipse;
- entries without a redshift that fewer than three sources list, up to 1.5 radii from the centre of a galaxy that three or more
  know: the pieces at the edge do most harm.

An entry with a redshift and a size, in three sources or more, is never a piece: it is a companion.

The answer is sure when all of this holds. If not, `doubt` says what fails:

- it is under 1.5 radii, and the next one is at least twice as far;
- somebody measured its size. The others count as 4" wide, which is only a guess;
- some source other than an image survey lists it. Legacy and SDSS tell galaxies from stars by their shape, and nobody looked at them one by one;
- PGC and SGA answered. They hold the large galaxies: without them, a small one behind can win. Other sources may fail.

How often this is right: [benchmark](benchmark.md).

## Known limits

- Services outside the registry, or with only a web page, are not reached. Known ones: Lasair (needs an
  account), Fink (same ZTF and Rubin alerts as ALeRCE), NOIRLab's NSC DR2 (too slow; DR1 is in the registry), CATS (Russia), the Russian half of eROSITA (not public).
- `batch --image` does not guess the observatory: give it with `--observatory`.
- Without `--observatory`, asteroids are placed as seen from the centre of the Earth (Eros was 17" off in January 2026).
- Very fast stars: only Gaia DR4 and SIMBAD look for them within 300".
- `region` is limited to 2 degrees and 5,000 rows per source; beyond that it says it is incomplete.
