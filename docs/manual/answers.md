## Verdicts

Read `complete`, `warning` and `essential_unanswered` alongside the verdict. A source may identify a star even while an essential archive is down. In contrast, a negative result needs every essential group to be accounted for. A source in that group can report a match, an empty result or known lack of coverage. The latter says nothing about an object outside the survey.

| Result | Interpretation and next step |
|---|---|
| identified | A compatible reliable classification exists. Check its class, epoch and separation. |
| listed | Compatible catalogue entry without a reliable classification. Inspect the source image. |
| uncertain | Stellar and galaxy classifications conflict, multiple unclassified objects from one source fit, only marginal matches remain with full essential responses, or only a sweep record fits. Resolve by hand. |
| inconclusive | No clear match and essential responses missing or pending. Wait for the final record and retry failures. |
| not_found | No retained main match or compatible sweep hit and every essential group accounted for. Check depth, artefacts and another exposure. This cannot establish a discovery. |

The five [unknown groups](unknown.html) follow those rows respectively as explained, only_listed, doubtful, could_not_be_known and nobody_has_it. A galaxy can explain detected light while leaving room for a new supernova.

## Offsets and chance

Where a row supplies proper motion and epoch, the lookup moves the position to the observation year on the tangent plane. Angular separation uses the great-circle distance. The effective sigma is the square root of the sum of the squared input error, catalogue floor and available row error. For example, 0.4″ input and 0.3″ floor with no row error give 0.5″. An offset of 1″ is then 2 sigma.

Up to 3 sigma is compatible. Beyond 3 through 5 is marginal. More distant rows fail the normal match cut. A larger error can make several neighbours compatible. Use a measured uncertainty and include astrometric calibration when preparing your own positions.

`chance` estimates an accidental neighbour in this catalogue. It uses local density and the larger of measured separation and effective error. A value of 0.02 means 2%. It can be null, does not change the verdict and cannot be multiplied across correlated surveys. See [the calculation](design.html#chance).

## Host galaxies

The ranking uses separation in directional galaxy radii. Shape, orientation and missing sizes matter. Compare `possible_hosts` with `host.sure` and `host.doubt`. A projected kpc offset depends on redshift. It cannot establish physical association. Read the [selection rules](design.html#host-galaxy) and [held-out comparison](benchmark.html).

Run [astrocrab host](host.html) on the saved answer to review field depth and independent spectra. **Check the depth before trusting a host.** The `sure` flag describes how well one candidate stands out among the available entries. In the [0.7.0 host test](science-validation.html#how-much-does-catalogue-coverage-matter), 1,755 of 1,878 strong assignments agreed with the historical position. When we silently removed every compatible center, 191 of 2,203 events still received a strong assignment. A reported catalogue outage suppressed the flag. Inspect deeper images, competing galaxies and redshift information before treating an association as physical.

## Search scope

`look` and `find` apply --type only to returned main matches. A verdict can refer to an object you filtered out. Star includes variable, galaxy includes active-nucleus, transient includes supernova. The explanations array highlights compatible transients, supernovae, variables, active nuclei and solar-system bodies. Ordinary galaxies are excluded there.

`region` selects capable sources in advance. It raises the main query row limit to 5,000 and skips the extra fast-star search. Subdivide a crowded circle if a service truncates. `--all` on a point can take minutes and visits additional VizieR and registry services. Inspect missing parts and failures. Records from those services alone can give at most uncertain.
