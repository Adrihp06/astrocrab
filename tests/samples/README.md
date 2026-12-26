Real answers, recorded on 2026-12-23 and unedited, except `tns.csv`: the header and four rows of
that day's public file. SIMBAD comes from its Harvard mirror: Strasbourg was down and returned
`cds_404.html`. Failures are simulated from these in `tests/failures.rs`.

`transits_ps.csv` and `transits_toi.csv` are some rows of the answers of the NASA Exoplanet Archive on 2026-12-24, unedited.
`transits_exact.csv` is made up: `scripts/transits_exact.py > tests/samples/transits_exact.csv` writes it again.

`tables/` holds what SExtractor 2.28.2 and Gnuastro 0.23 wrote from a public science image of ZTF (field 557, 2023-11-11). `gnuastro_names.txt` was
made by hand and written again by its Table program. `detect.csv` holds six lines of what `astrocrab detect` wrote from another one (field 473,
2022-04-06), and `detect_nowhere.csv` two of the same image without the `CTYPE` of its header.

`sn2024ana.zip` has the answers of every archive around that supernova, asked on 2026-12-25 and unedited. `tns.json` is what `local match` says.

For cutout, recorded on 2026-12-25, unchanged. The 5 arcsecond requests include a three-pixel margin.

- `legacy_cutout.fits` from the [DR10 viewer](https://www.legacysurvey.org/viewer/fits-cutout?ra=150.100000&dec=2.200000&layer=ls-dr10&pixscale=0.2620&size=26&bands=r).
  Legacy Surveys / D. Lang (Perimeter Institute), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
  `legacy_500.html` is the viewer's error page.
- `ps1_blank.fits` from [CDS hips2fits](https://alasky.cds.unistra.fr/hips-image-services/hips2fits?hips=CDS%2FP%2FPanSTARRS%2FDR1%2Fr&ra=150.000000&dec=-40.000000&width=26&height=26&fov=0.00180556&projection=TAN&format=fits).
  All NaN. PS1 Science Consortium, HiPS by CDS, CNRS/Université de Strasbourg ([ODbL 1.0](https://opendatacommons.org/licenses/odbl/1-0/)).

`crabfits/tests/samples/wise_sky.fits` is only a header: 16 x 16 pixels, all zero, with the header of the WISE band 2 frame `02659r140-w2-int-1b` (observed 2019-02-02, public data of the NASA/IPAC Infrared Science Archive, WISE / NASA, JPL-Caltech, UCLA). It carries a SIN projection with SIP terms. The positions that `crabfits/tests/sky.rs` expects for it were computed with Astropy.
