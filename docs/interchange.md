# Interchange: Astrocrab with other programs

Astrocrab writes plain files that other programs read, and sends them by SAMP. Positions are ICRS decimal degrees. Pixels follow FITS: the
**centre of the first pixel is 1,1** and y grows **upwards**. Nothing here says that an object is new: a match is a coincidence of positions,
and a catalogue that did not answer is not an absence.

Everything below can be tried with the files in `examples/interchange/` (and the zip made by `scripts/interchange_examples.sh`).

## What each file is for

| Command | File | Read by |
|---|---|---|
| `annotate IMG --siril marks.csv` | `ra,dec,name,diameter,mag,type` (degrees, diameter in arcmin) | Siril `show -list=marks.csv` (GUI console only) |
| `annotate IMG --ds9 marks.reg` | DS9 regions in `image` coordinates, with a comment naming the image size and part | DS9 (Region > Open) |
| `annotate IMG --votable marks.vot` | VOTable 1.4: 32 typed columns, units, UCDs, null values, `image_*` PARAMs | TOPCAT, Aladin, Astropy |
| `annotate IMG --ecsv marks.ecsv` | ECSV 1.0, same columns | Astropy (`Table.read`) |
| `annotate IMG --gnuastro marks.txt` | Gnuastro text table, `# Column N: NAME [unit, type, blank] comment` | `asttable` and the rest of Gnuastro |
| `annotate IMG --csv marks.full.csv` | the 54-column CSV | spreadsheets, `examples/interchange/pixinsight/AstrocrabMarks.js` |
| `samp table|image|point` | nothing written: tells the programs of a SAMP hub to load a file or point at a position | TOPCAT, Aladin, DS9 |
| `identify IMG --ds9` | nothing written: asks DS9 for a click and runs `identify` there | DS9 + `xpaget` |

An export never overwrites its input image (or any input file, under any name, hard links included): it fails and keeps the original.

Columns of the typed tables: `id name label mark kind catalogue_class ra dec x y position_basis error_arcsec snr flux flux_error fwhm_pixels
ellipticity angle_deg mag mag_error mag_from redshift diameter_arcmin axis_ratio position_angle_deg catalogue_sources match_name match_kind
match_separation_arcsec match_confidence group flags`. Unknown numbers are `NaN` (floats), `-1` (integers, declared as `null` in the VOTable) or
empty text (`-` in Gnuastro text). A detection that matches a catalogue object keeps both: `name` is the detection, `match_name` the object, and
`match_separation_arcsec` and `match_confidence` say how close and how sure.

## Siril

`astrocrab annotate image.fits --siril marks.csv`, then in the Siril GUI, with the plate-solved image loaded, type `show -list=/full/path/marks.csv`
in the console. Siril documents `show` as GUI-only: it cannot run in a script, from `-s` or in pipe mode (`-p`): both answer "This command cannot
be used in a script".

What Siril 1.4.6 did with our file (real GUI, see "What was run"):

* `ra` and `dec` are decimal degrees; the console prints them in sexagesimal and they match (`d1` 150.1011266, +2.1907410 is 10 00 24.3 +02 11 26.7).
* `diameter` is the **diameter in arcminutes** and is only the catalogue's (never a measured FWHM): 0.3 arcmin on the 0.262 arcsec/pixel test image drew
  a circle of 34 pixel radius, as it should. A row without diameter is drawn as a cross.
* `mag` only when a catalogue published it. **Siril prints an empty `mag` as `mag:0.0`**: that 0.0 is how Siril shows "no magnitude", it is not a
  value from any source and it is not our file's (the cell is empty). A detection never gets a catalogue magnitude as its own.
* Names: accents and other scripts (`Café ñandú Æøå`, `Ωmega 日本`) arrive intact (the box glyphs of the CJK in a screenshot are only the missing font of the
  test display), as do spaces, `~`, `=`, `;`, `#`, `[ ]`, `{ }`. Siril drops `"` and `'`.
* **Siril does not read CSV quoting.** It splits a line at every comma, and one line with a comma in the name made it refuse the **whole list**
  ("Malformed line found", nothing drawn). So that `--siril` file always loads, the `name` and `type` columns of **this file only** write `,` as `;` and
  `"` as `'` (`Foo, bar` is shown as `Foo; bar`). The exact catalogue name stays unchanged in `--csv`, `--votable`, `--ecsv`, `--gnuastro` and the JSON report.

## PixInsight

`examples/interchange/pixinsight/AstrocrabMarks.js`: open the **same** image, make it the active window, run the script and pick the full CSV
(`--csv`). It draws on a **new window**, a copy; the original is never changed. Axes: `px = x - 0.5`, `py = H - y + 0.5`, because the
file's first row is at the bottom and PixInsight counts from the top-left corner with the first pixel centred at 0.5. If your image has been
flipped, set `FLIPPED = true` at the top. The script refuses the CSV (and draws nothing) if marks fall outside the image, the usual sign of
the wrong image. **It has not been run in PixInsight** (see the table).

## DS9

`annotate IMG --ds9 marks.reg`, then Region > Open on the same image and part. The first lines of the file state the image size and part. DS9
treats a header without `RADESYS` as ICRS, so asking it for FK5 shifts positions by about 0.02 arcsec; compare in ICRS.

### Click in DS9, then `identify`

```console
$ ds9 sky.fits &                        # or: ds9 -title mine sky.fits
$ astrocrab identify sky.fits --ds9     # click on the source; Escape in DS9 cancels
$ astrocrab identify sky.fits --ds9 mine --ds9-wait 120 --report out.html
```

Astrocrab runs `xpaget NAME iexam any "{'$x|$y|$width|$height|$filename'}"` (an argument list, never a shell). Before waiting it checks that DS9
shows **this file and part** (same size and WCS keywords), that **block is 1** (else it tells you `xpaset -p NAME block to 1`), that a frame is
loaded, and the frame again after the click, so a click on another frame or file is refused. The pixel is DS9's `image` coordinate, origin 1,1,
exactly what `--pixel` takes. With several viewers (`xpaget xpans`) it asks you to choose with the name. Escape cancels (exit 1, no report). If
DS9 is busy or XPA fails, the error says so. After a cancel DS9 stays blocked until one click or key: that is DS9's own behaviour. DS9 cannot
open paths that contain `;`, `[`, `{` or `"`, so those cannot be used with `--ds9`.

The report then lists the object found with links per catalogue, matches and separations, no-coverage, and nearby candidates. For the
web image `sky.fits` the NED objects COSMOS 1622959 (0.15") and COSMOS 1622958 (1.42") are two objects: they are never joined with "=". The
host-galaxy block states the *preferred by geometry* galaxy and, whenever the position is also inside another galaxy's extent, lists it with its
separation and radii, and says that the preference is not a physical identification.

## TOPCAT, Aladin and SAMP

Start TOPCAT or Aladin (they run a hub, or join one), then:

```console
$ astrocrab samp clients
$ astrocrab samp table marks.vot                  # TOPCAT and Aladin load it
$ astrocrab samp table marks.vot --to topcat      # only TOPCAT
$ astrocrab samp image sky.fits --to ds9
$ astrocrab samp point 150.1057 2.1932
```

SAMP 1.3 Standard Profile, written with the standard library only. It refuses a hub that is not on this computer (loopback), checks that a table
is XML and an image starts with `SIMPLE  =`, and sends `file:///...` with the path percent-encoded (spaces, `#`, `%`, accents). It sends the
address of a file, not the data. Exit 0 all answered, 2 some refused, 3 no hub or nobody listens. `--lockfile`, or `SAMP_HUB=std-lockurl:file://PATH`,
or `~/.samp`.

Aladin 12.060 answers `table.load.votable`, `coord.pointAt.sky` and `samp.app.ping` at once, but **never answers `image.load.fits`**: `samp image`
waits for `--timeout` seconds and reports `no_reply`, and whether the image appears in Aladin varies from run to run. An independent client with the
standard library sees the same silence, so it is not the file URL or our message; use `--timeout 5` to not wait, and look at Aladin. DS9 answers.

## Gnuastro, both ways

```console
$ astrocrab annotate sky.fits --gnuastro marks.txt
$ asttable marks.txt -c ra,dec,name --range=snr,20,1e9 -o bright.fits      # also .txt
$ astrocrab batch bright.fits            # reads positions and names back; no changes needed
```

`batch` and `unknown` read Gnuastro text and FITS tables (docs/tables.md). Strings in Gnuastro text are fixed width and ASCII, so non-ASCII
letters become `?` there (the VOTable and ECSV keep them).

## Python and Astropy

`examples/interchange/python/astrocrab.py` calls the CLI with `subprocess.run([...], shell=False)`, returns parsed JSON, and tells apart exit 0,
3 (partial: some service did not answer) and errors. A file name with spaces, quotes or `;` is one argument. `example.py` writes the tables,
reads the VOTable and ECSV with Astropy, and runs `identify`.

```python
from astrocrab import Astrocrab, read_votable
a = Astrocrab()
paths = a.annotate_tables("sky.fits", "out")
table = read_votable(paths["votable"])          # units and UCDs kept
report = a.identify("sky.fits", pixel=(50, 35)).data
```

## N.I.N.A.

N.I.N.A. documents its **External Script** instruction as "an instruction to start a custom executable file from your file system". It does not
document arguments or placeholders, so none is assumed: `examples/interchange/nina/astrocrab-after-capture.{sh,cmd}` take the image as their first
argument, or the newest FITS in a folder you edit, and run `annotate --offline` (no network during a session) writing new files. Test the script from a
terminal; then point the instruction at it. The Windows `.cmd` and the instruction inside N.I.N.A. were not run.

## Before you share a report

A report written with `--report` (HTML, Markdown or JSON) shows the paths that were used when it was made. If they are absolute they can contain
your user name or the name of your computer. Save reports with relative paths, from the folder of the image, and read them before sending them
to anyone. The HTML page of `view` keeps file names only, never folders.

## What was run

"Format" means the file was parsed back by our tests or by a library against its specification. "Application" means the named program really ran on
the output (all under Xvfb, from the official Debian packages extracted without privileges, and removed afterwards).

| Tool | Format tests | Application tests actually run | Not verified |
|---|---|---|---|
| Siril 1.4.6 (official AppImage) | CSV columns and degrees against the Siril annotation docs (`tests/annotate.rs`); names with commas, quotes and other punctuation (`names_that_are_not_safe_are_text_everywhere_and_nothing_else`) | real GUI under Xvfb, `show -list=` typed in its console: 72 detections drawn, positions equal to ours, diameters in arcmin, accents kept; a comma in a name **failed the whole import** (fixed, see Siril) and the file written by the fixed program loads **74 of 74 rows** with names holding commas, quotes, `;`, `#`, brackets and braces (`scripts/interchange_siril.sh`) | Siril on Windows/macOS; the python and SPCC parts of Siril (it tried to update them by itself). 1.2.6 was only started in an earlier run |
| PixInsight | geometry and CSV reading of the script, with a node mock (`scripts/interchange_pixinsight_mock.js`) | none (proprietary, not available) | the PJSR calls (`Graphics`, `ImageWindow`, `File.readLines`) follow the public reference but were never run |
| DS9 8.6 | regions header and values (`tests/interchange.rs`) | real DS9 + XPA: regions loaded and compared; `identify --ds9` with a real click, frame changes, wrong file, block, Escape, several viewers, paths with spaces, XPA errors: 32/32 (`scripts/interchange_ds9.py`) | DS9 on macOS or Windows; XPA over the network (only `local`) |
| TOPCAT 4.10.3 / VOTable | VOTable 1.4 read by Astropy with `verify=exception`; STILTS (TOPCAT's engine) reads it, nulls blank | real TOPCAT GUI: `samp table` replied ok, table shown with 72 rows and 32 columns (`scripts/interchange_topcat.sh`, screenshot saved) | other TOPCAT versions |
| Aladin 12.060 | as above | real Aladin with an isolated home: `samp table` ok (replied in 0.6 s), `samp point` ok, `samp.app.ping` ok; `image.load.fits` **gets no reply** (30 to 90 s waited) and loaded the image in some runs and not in others (fresh instance, 70 s later still the start screen). An independent client written with the standard library (`scripts/interchange_samp.py` style, asynchronous `call`) sees the same silence, so it is Aladin's behaviour, not our message (`url`, `name`, `image-id`, valid `file://` URL); `samp image` reports `no_reply` and says that the program may still have done it | Aladin Lite (browser); why Aladin does not answer `image.load.fits` |
| SAMP | XML-RPC with a hub written for tests (`tests/interchange.rs`: file URL with spaces and `#`, unregisters, no listener, dead hub, remote hub refused) | Astropy hub and receiver, 19/19 (`scripts/interchange_samp.py`); TOPCAT and Aladin as above | JSON/other profiles; web profile |
| Gnuastro 0.23 | text format written and read by our tests | real `asttable` reads our text (32 columns, 72 rows), filters, writes text and FITS; `astrocrab batch` reads both back with the same names and positions, 9/9 (`scripts/interchange_gnuastro.py`) | other Gnuastro programs on our files |
| Astropy 8.0.3 | | VOTable and ECSV read with `Table`, equal values; the helper `astrocrab.py` run | |
| N.I.N.A. | the script logic, with an odd file name (spaces, `;`, `'`) | none | the instruction itself, its arguments, Windows |

The scripts end only the processes they started, by the PID recorded at start (see `scripts/interchange_topcat.sh`), never by name.
