# Tables of detections

`astrocrab batch` and `astrocrab unknown` read the tables that other programs write after finding the objects of an image. They are recognised by
what is in them, not by the name of the file. The standard error says which columns were taken, and in which units.

```console
$ astrocrab unknown objects.ldac --image photo.fits --observatory I41
objects.ldac: FITS table LDAC_OBJECTS, 2235 rows
objects.ldac: position from ALPHAWIN_J2000, DELTAWIN_J2000 (degrees, or hours if written 12:34:56)
objects.ldac: error from ERRAWIN_WORLD, ERRBWIN_WORLD (the larger one, in degrees), plus 0.3" for the placing of the image
objects.ldac: identifier from NUMBER
objects.ldac: flags from FLAGS
```

| Format | How it is recognised |
|---|---|
| FITS, binary or ASCII, `.fits.gz` included | its first bytes. Of several tables, the one that has positions: in `FITS_LDAC` it is not the first |
| Gnuastro, text | `# Column 1: RA [deg, f64, nan] comment` |
| SExtractor, `ASCII_HEAD` | `#   1 NUMBER   Running object number` |
| CSV or TSV with a header | the first line starts with two words, not with two numbers |
| `RA,DEC,NAME,ERROR,DATE,OBSERVATORY` without a header | everything else, as always. Only for `batch` |

A SExtractor catalogue in plain `ASCII` does not say what its columns are, and `ASCII_VOTABLE` is not read: use `ASCII_HEAD` or FITS. JSON is not
read either: `astrocrab detect` writes a CSV with the same columns, `astrocrab detect photo.fits | astrocrab unknown - --image photo.fits --observatory I41`.

## Columns

Capital letters do not matter. Sky positions go first; pixels are only used if there are none, and then `--image` is needed. The first pixel is 1,1, as in
FITS: programs in Python often count from 0, and then 1 has to be added before.

| | Names |
|---|---|
| Sky | `ALPHAWIN_J2000`, `ALPHA_J2000`, `ALPHAPSF_J2000`, `ALPHAPEAK_J2000`, the same with `_SKY`; `RA`, `RA_DEG`, `RAJ2000`, `RA_ICRS`, `ALPHA`, `RIGHT_ASCENSION`..., each with its declination |
| Pixels | `XWIN_IMAGE`, `X_IMAGE`, `XPSF_IMAGE`, `XPEAK_IMAGE`; `X`, `X_PIXEL`, `X_PIX`, `XPIX` |
| Error | that of the same SExtractor position (`ERRAWIN_WORLD`, `ERRX2_WORLD`, `ERRA_IMAGE`...); `ERROR_ARCSEC` (`detect`), `ERROR`, `ERR`, `POS_ERR`, `RADEC_ERR`..., `RA_ERR` and `DEC_ERR`, `E_RAJ2000` and `E_DEJ2000`, `X_ERR` and `Y_ERR`... |
| Identifier | `NAME`, `ID`, `OBJ_ID`, `OBJECT_ID`, `SOURCE_ID`, `NUMBER`, `LABEL`...; for the clumps of Gnuastro, `object/clump` |
| Flags | `FLAGS`: words, or the number of SExtractor, which is turned into words |
| Date, observatory | `DATE`, `OBSERVATORY`, only in CSV and TSV |

If the names are others, or several columns could be the same thing, it stops, lists the columns, and one option solves it:

```sh
astrocrab unknown mine.csv --columns ra=lon,dec=lat,error=sigma:deg,id=key ...
```

The roles are `ra`, `dec`, `x`, `y`, `error`, `id`, `flags` and `table` (the name or the number of a table of the file). `error` takes its unit after a
colon, and `error=none` leaves it out.

## Position errors

An error in degrees read as arcseconds would make every detection match, or none, so the unit is never guessed:

- it comes from the table (`TUNIT`, or between brackets), from the end of the name (`_arcsec`, `_deg`, `_mas`, `_pix`) or from `--columns`. Without any of them, it stops;
- `error` alone is the exception: that is how Astrocrab calls it, in arcseconds. If all of them are under 0.001", it stops, because they must be degrees;
- if it is there as an angle and in pixels, the angle counts. With two angles, it stops;
- errors only in pixels need `--image`. Without it they are not used, and it says so.

If each axis has its error, the larger one counts.

Whoever measures on the pixels gives the error of the centroid, often thousandths of an arcsecond, and nothing about how well the image is placed in the sky.
So 0.3" are added to it (in squares), the same in `batch` as in `unknown`, for SExtractor, for `astrocrab detect`, and for any table that gives its error in
pixels, alone or next to the angle. In an image of ZTF, bright stars of `detect` were 0.07" to 0.14" from Gaia, with errors of 0.004" to 0.06". Any other error is used as it comes in `batch`, and raised to 0.3" in `unknown`. A table without errors gets 1", like everything else in Astrocrab. Gnuastro's MakeCatalog
(0.23) writes none.

## Rows

`row` counts from 1 and is in every answer, with the identifier as `name`: use `row` to join them, because identifiers can be repeated.

A row without a position (empty, NaN, or both zero), out of the image, or with an error over 60" cannot be asked about. The standard error counts them, `batch`
writes `{"row": 7, "name": "7", "error": "it has no position"}`, and `unknown` lists them in `not_asked`. If no row at all is good, or a
position is not in the sky, it stops: that is the wrong column, or the wrong image.
