# Positions at the observation epoch

A star can move across several pixels between the catalogue and your exposure. Use this local CSV layout with `annotate --catalogue`, `doctor --catalogue`, `compare --catalogue`, `investigate --catalogue` and `photometry --references`. The numbers below are an illustrative input.

```csv
ra,dec,name,ref_epoch,pmra,pmdec
150.10569809,2.19317052,ref-1,2016,45,-120
150.10814900,2.19435800,ref-2,,,
```

Right ascension and declination are in degrees. The reference epoch is a Julian year. The eastward motion already includes cos(declination). Both motions are in milliarcseconds per year. This follows the [Gaia source convention](https://gea.esac.esa.int/archive/documentation/GEDR3/Gaia_archive/chap_datamodel/sec_dm_main_tables/ssec_dm_gaia_source.html). Supply the epoch and both components together. A position without a motion stays fixed. Missing velocity information can still bias a field fit.

Astrocrab adds east and north displacements on the tangent plane at the original unit vector and converts the projected direction back to the sky. The UTC observation time gives an approximate Julian year, 2000 + (JD − 2451545)/365.25. No parallax, perspective acceleration, radial velocity or precision time-scale conversion enters the shift. Nearby fast stars may require a fuller model such as [Astropy space motion](https://docs.astropy.org/en/stable/coordinates/apply_space_motion.html).

The original motion solution stays attached to saved entries so a replay can project from the reference position again. `compare` uses the science epoch. `investigate` uses the closest approach to the search position among dated images, and reports the year of that approach. A close approach is positional evidence only. If the UTC epoch cannot be established, known moving rows are omitted and the report records the gap. A photometry target with unknown epoch and declared motion has no forced flux in that frame.

## Validate a field

Read the astrometry check in `doctor --json`. A successful affine fit with at least 16 retained pairs can include `cross_validation`. The program omits every fourth pair in turn and predicts those positions with the remaining pairs. It gives the RMS in pixels and arcseconds, and the 95th percentile in pixels. Missing or unstable fits return null. These diagnostics are conditional on the associations selected using the field. For an external accuracy estimate, use a second reference sample or a separate exposure.
