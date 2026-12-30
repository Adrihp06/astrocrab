# Host evidence for a transient

Start with a saved position lookup. Only the first command below contacts services. The second command reads the saved file on your computer. A JSON report from `identify` works too.

```sh
astrocrab look 210.910675 +54.311651 --error 0.5 --json > answer.json
astrocrab host answer.json
```

Read three separate results.

1. **Geometry.** `host.sure` is the historical ranking flag. It describes a preference among the entries supplied to the ranker. `host_evidence.geometry` distinguishes `preferred`, `uncertain`, `no_candidate` and `legacy_unverified`. Repeat the lookup if the saved association predates the separation of competing entries or contradicts the first candidate or available row counts. The replay check compares the stored fields. It cannot reconstruct missing entries or authenticate the saved file.
2. **Coverage.** Check the two large-galaxy catalogues separately. `inside` means a known footprint. `footprint_unknown` means the request succeeded without a footprint guarantee. `outside`, `pending`, `unavailable` and `not_asked` all leave a gap. A row count of zero differs from null, which means no count is available. Contributing to a merged position does not establish independent support. All these states leave the local limiting magnitude unknown. A faint or extended galaxy can be missing even in an apparently empty field.
3. **Physical evidence.** Supply independent spectra and local completeness tests if available. The program leaves the physical association unconfirmed even with consistent redshifts. Inspect the spectra, the alternative galaxies and the image at a comparable depth.

A cone can return nearby galaxies while its centre lies outside the survey. `sources[].inside_footprint` describes the query point, independently of `status` and the galaxy count. Absence of the field in a new lookup means the footprint is unknown. A historical SGA match with only `coverage_known=true` leaves the side of the boundary unknown. A historical empty reply with known coverage used a separate `not_covered` status outside. An `empty` match list alone never determines the galaxy count in the cone.

For a position assembled from multiple entries, inspect the names, offsets and `redshift` in `merged_from`. Older files may lack per-entry redshifts. If the reported numbers differ, a new lookup leaves the merged `redshift` and `separation_kpc` null. The preferred candidate then carries `merged_redshifts_differ` in the review list. Any numerical difference triggers this provenance check, even a rounding difference. Catalogues may share measurements, give photometric estimates or use different frames. Agreement does not demonstrate independence, spectroscopic confirmation or physical association.

Rust callers can inspect `outcome.host_evidence.geometry()` and each `Survey` from `large_galaxy_catalogues()` using the public `Geometry` and `Access` enums in `astrocrab::host::evidence`. Read `review()` and `action()` alongside them. Callers constructing Rust struct literals should supply `Report::inside_footprint` and `Part::redshift`, using `None` where unknown.

The desktop and offline viewers display the catalogue coverage of an answer tied to the selected position. Each block retains the time of its own search. A saved host is never assigned to a new measurement.

## Reproduce a shallow search and discrepant redshifts

Here is a synthetic pair of files. The numbers illustrate the input format. The limiting magnitude is a made-up recovery measurement for this exercise. Never use it as an SGA survey limit.

Save as `answer.json` in a new directory.

```json
{
  "position": {"ra": 10, "dec": 2},
  "complete": true,
  "sources": [
    {"source": "pgc", "status": "match", "coverage_known": true},
    {"source": "sga", "status": "empty", "coverage_known": true}
  ],
  "host": {
    "name": "A", "position": {"ra": 10.001, "dec": 2},
    "sources": ["pgc"], "sure": true, "alternatives": []
  },
  "possible_hosts": [{"name": "A"}]
}
```

Save the measurements as `limits.json`. Both `limits` and `spectra` are optional. The position and each limiting magnitude must refer to the search being reviewed. Supply apparent magnitudes in the same band and magnitude system, measured for the indicated population. Galaxy size, profile, crowding and local background matter. Keep the references so another observer can verify the tests.

```json
{
  "ra": 10, "dec": 2,
  "limits": [
    {"source": "sga", "band": "r (AB)", "limit_mag": 20, "target_mag": 22,
     "population": "compact", "completeness": 0.8, "reference": "synthetic injection test"}
  ],
  "spectra": {
    "galaxy": "A", "galaxy_ra": 10.001, "galaxy_dec": 2, "frame": "barycentric",
    "transient_z": 0.03, "transient_sigma": 0.001, "transient_reference": "synthetic spectrum 1",
    "galaxy_z": 0.04, "galaxy_sigma": 0.001, "galaxy_reference": "synthetic spectrum 2",
    "velocity_scatter_z": 0.001
  }
}
```

```sh
astrocrab host answer.json --context limits.json --json
```

Expect `geometry=preferred` and `context_limits[0].state=too_shallow`. The hypothetical target is two magnitudes fainter than the measured 80% completeness limit. If the target is brighter, `within_reported_limit` still carries the declared recovery fraction. A missing reply or unknown footprint takes precedence over that numerical comparison. The field-specific tests are kept apart from the depth known directly from catalogue responses.

Use the top-level `action` for the next step and `review` for every outstanding warning. This example returns `review_redshift_tension`, with both `redshift_tension` and `too_shallow` in `review`. If both spectra gave the same redshift, the shallow test would still recommend `inspect_deeper_image`. The nested `catalogue_evidence` describes only the original lookup and stays unchanged when you add context. A consistent pair of supplied spectra cannot clear a disagreement among merged catalogue entries.

The spectral difference is 5.77 standard deviations, flagged as `tension`. The statistic is the absolute redshift difference divided by the quadrature sum of both independent one-sigma errors and any additional velocity scatter expressed in redshift units. Use the same reference frame and supply zero scatter only when appropriate. Values up to three sigma are labelled `consistent` for review. The calculation cannot detect a redshift copied from a proposed host, correlated errors or a biased transient fit. A supplied spectrum must match the candidate name and centre, and the context must match the query position, both within 0.01 arcseconds. The program does not match candidates by name alone.

## What happens when galaxies are absent

The [frozen field test](science-validation.html) has 2,203 events. With both catalogues there were 1,878 clear geometric preferences, 123 disagreeing with the reference centres. With all compatible centres withheld there were still 191 preferences among 329 returned candidates. The regression test replays those recorded decisions across four conditions and checks that none becomes a physical confirmation. It does not remeasure the sky, improve the historical ranking or estimate the probability for an individual field.

For background on directional light radii and catalogue limitations, see [Gupta et al. (2016)](https://iopscience.iop.org/article/10.3847/0004-6256/152/6/154).
