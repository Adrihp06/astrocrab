## Files and freshness

The data directory is `ASTROCRAB_DATA` if set, otherwise `$XDG_DATA_HOME/astrocrab` or `~/.local/share/astrocrab`. The override is the directory itself. The shared engine creates it and opens `astrocrab.db` (SQLite WAL, 60-second busy timeout). Even image and health inspection can open this database. Detect bypasses it. Keep the directory writable on local storage.

The database holds catalogue copies, TNS history, registry services, check results, recent server failures and request statistics. It is not a reusable cache of every sky answer. Back up the entire closed directory before moving it. Do not remove individual WAL files. A clean directory isolates a test but starts without local data, history or quarantine records.

```sh
export ASTROCRAB_DATA="$HOME/astrocrab-study"
astrocrab sources --json
astrocrab local update
```

TNS uses daily files and then hourly increments. Daily retry attempts are spaced by 30 minutes. The confirmed exoplanet position list and the two transit tables normally refresh after three days. Position copies become stale after 72 hours (TNS) or 30 days (exoplanets). Inspect gaps and required cutoffs separately. Registry refresh normally reuses a list younger than seven days. Force it with `sources --update`. The request log keeps 90 days and checks retain up to 400 entries per source.

## Source overrides

Place trusted UTF-8 `.toml` files in `$XDG_CONFIG_HOME/astrocrab/sources/` or `~/.config/astrocrab/sources/`. The filename extension must be lower-case. The same id replaces a whole definition. Avoid duplicate ids across files. Move an override outside this folder to revert. Inspect [the built-in definitions](catalogues.html) before changing any endpoint.

Start from a complete TOML example. Set id, title, country, protocol, HTTPS urls, radius, error_floor and canaries. TAP and VizieR need a table and column mappings. Cone needs columns. Defaults include ICRS frame, 30 seconds, 500 rows, reliable true and all_sky false. Class strings ending in ~ match prefixes. Use known objects and empty positions to test a change. Check `sources` for parsing errors and then run `check ID` against the network. A typo in an unknown field can stop source loading.

## Network and privacy

Point, region and field queries send sky positions or field centres and radii. Moving-object services receive time and site. Find can send the supplied name to remote resolvers. The program identifies itself and its version. Failed system name resolution can fall back to Cloudflare DNS for the hostname. Main definitions use HTTPS. Some extra registry endpoints in --all use HTTP. Only enable that sweep for coordinates you can share.

The observing commands `investigate`, `photometry`, `deep`, `stack` and `restore` work locally. The viewer can request data at startup with `--online` or `--survey`. Restoring a saved comparison reuses its embedded cutouts. Pressing Q in a desktop window requests a position lookup. Start with `--offline` to prevent it. Saved sessions, exports, HTML pages and JSON reports can contain coordinates, filenames or paths. Inspect the files before sharing them.

FITS pixels stay local. Survey cutouts send position, geometry, band and survey parameters. Use --no-survey to stay offline. Image, detect, log, sources without --update, local match, local transits and local load-tns require no target lookup. The last imports history. Check sends reference queries. Updates fetch catalogues without a target. Local logs omit queried positions. Saved output files and shell history can still reveal them.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Completed, including negative or inconclusive verdicts, per-row errors, and confirmed absence of survey coverage. |
| 1 | Application error such as invalid data, missing WCS for image, unknown source, unresolved name or I/O failure. |
| 2 | Invalid CLI syntax, or a completed analysis with warnings. Check the output. Examples include an excluded exposure, a missing comparison measurement, an omitted diffuse scale, a degraded subtraction or a diagnostic warning. |
| 3 | Region has failed sources, check has a non-OK main result without quarantine, local update has a failed refresh, or cutout, identify, annotate or compare has unresolved survey failures. |
| 4 | A checked main source is quarantined, an image diagnostic failed, or a comparison pair was rejected. In service checks this takes priority over 3. |

See the individual guides for [doctor](doctor.html), [investigate](investigate.html), [photometry](photometry.html), [deep](deep.html), [moving](moving.html) and [compare](compare.html). For these analyses, inspect the saved flags before interpreting an exit code.

Registry rotation counts are separate from the main check exit decision. A completed lookup can still have failures. Inspect JSON before promoting results.

## Troubleshooting

**Missing magnitude or evidence grade.** Check [the measurement rules](view.html#local-depth-and-evidence), including units, filter, instrument and time. A local file with no usable zero point can still provide flux and a limit in image units. A survey cutout can have several contributing epochs. Inspect each layer before interpreting an exclusion.

| Symptom | Action |
|---|---|
| Unknown cutout | Check the executable path and [build](install.html#build-a-checkout). |
| No WCS, wrong scale or off-frame pixel | Verify the chip and one-based coordinates. Plate-solve a copy and retain the original. |
| Ambiguous columns or units | Use [explicit mappings](tables.html#columns). Do not guess degrees versus arcseconds. |
| Empty or stale copies | Inspect header problems and refresh online. Preserve earlier TNS files for historical work. |
| Busy or timed out | Reduce batch jobs, wait, then inspect `astrocrab log SOURCE`. Do not bypass a refusal. |
| All servers unavailable | Check connectivity and DNS before blaming the catalogues. |
| Unreadable response or quarantine | Inspect `check SOURCE --json`, recent logs and the source definition. A contract failure quarantines immediately. Three consecutive outages spanning at least a day can also quarantine. A good check restores service. |

See the [request failure fields](formats.html#health-reports) and [design notes](design.html#failures-and-the-log).
