Real answers, recorded on 2026-12-23 and unedited, except `tns.csv`: the header and four rows of
that day's public file. SIMBAD comes from its Harvard mirror: Strasbourg was down and returned
`cds_404.html`. Failures are simulated from these in `tests/failures.rs`.

`transits_ps.csv` and `transits_toi.csv` are some rows of the answers of the NASA Exoplanet Archive on 2026-12-24, unedited.
`transits_exact.csv` is made up: `scripts/transits_exact.py > tests/samples/transits_exact.csv` writes it again.

`tables/` holds what SExtractor 2.28.2 and Gnuastro 0.23 wrote from a public science image of ZTF (field 557, 2023-11-11). `gnuastro_names.txt` was
made by hand and written again by its Table program. `detect.csv` holds six lines of what `astrocrab detect` wrote from another one (field 473,
2022-04-06), and `detect_nowhere.csv` two of the same image without the `CTYPE` of its header.

`sn2024ana.zip` has the answers of every archive around that supernova, asked on 2026-12-25 and unedited. `tns.json` is what `local match` says.
