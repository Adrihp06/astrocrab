# Astrocrab static site

Serve the contents of `site/` at the origin root. No compilation, backend,
environment variables, analytics, CDN requests or client-side uploads are needed.
Preview with `python3 -m http.server 8080 --bind 127.0.0.1 --directory site`.
For a clean local archive after committing, run
`git archive --format=tar.gz -o "$HOME/astrocrab-site.tar.gz" HEAD:site`.
Extract into an empty static document root with index.html as the directory
index. Serve over HTTPS for clipboard access, with Python files served as
static downloads and CGI disabled. Preserve the font licences and credit.

## Offline verification

Build the 0.6.3 release candidate (or extract a published release) and check its SHA256SUMS. Run
`ASTROCRAB=/absolute/path/to/astrocrab sh scripts/check-site.sh`
with Python 3. The reference CSV comes from a Linux x86_64 build; the public v0.6.2 build also passes. Until v0.6.3 is published no check
validates its download URLs: they are tested only by `scripts/check-manual.py` for shape, and after publication by the steps in the
review package (`gh release view v0.6.3`, the seven archives and `SHA256SUMS`).
Batch uses a header-only input in this test to avoid catalogue traffic.
For independent checks from site/, use TOPCAT's bundled STILTS and Astropy
Regions in an environment where they are installed.

```sh
java -jar /path/to/topcat-full.jar -stilts tpipe in=sources.csv ifmt=csv omode=count
python3 -c 'from regions import Regions; print(Regions.read("field.reg", format="ds9"))'
```

Expect 16 columns and 3 rows. Regions returns three circles with centres
one pixel below CSV values on each axis because Python uses zero-based pixels.
The sample is independent of the Crab Nebula example. It contains Gaussian peaks
at zero-based (35,42), (115,98), (153,55) with amplitudes 480, 850, 230,
variance 3 pixels squared, over Gaussian background (mean 1000, sigma 10,
NumPy default_rng seed 42). Values are rounded to signed 16-bit integers.
The mock TAN solution and positions have no observational meaning.

The photograph is the [ESA/Hubble screen JPEG](https://cdn.esahubble.org/archives/images/screen/heic0515a.jpg)
displayed with a CSS crop. The source credit and licence are on the page.
Latin WOFF2 fonts are from Fontsource under their bundled OFL terms.

## Regenerate and verify the manual

Serve the committed files directly. The generator is only needed when authoring.
Use Python 3.11+ with Markdown 3.11.5 and beautifulsoup4 4.15.0. With uv,
run these commands at the repository root, substituting the two binaries.

```sh
export ASTROCRAB_DEV=/path/to/development/astrocrab
export ASTROCRAB=/path/to/release/astrocrab
uv run --no-project --with Markdown==3.11.5 --with beautifulsoup4==4.15.0 python scripts/manual.py --verify "$ASTROCRAB_DEV" --release "$ASTROCRAB"
uv run --no-project --with beautifulsoup4==4.15.0 python scripts/check-manual.py --urls
sh scripts/check-site.sh
git diff --exit-code -- site/manual
```

With no arguments scripts/manual.py uses docs/manual/help.json, the recorded
development help. Use --capture "$ASTROCRAB_DEV" only for an intentional
refresh. Update the command examples in docs/manual/commands.json first.
Review both snapshots and rendered changes. The generator also reads docs/*.md, docs/hosts, crabfits/README.md, the
Markdown and HTML fragments under docs/manual and the source TOML files.
Review links when moving headings. The checker crawls local files and
fragments, and --urls lists external resources for separate HTTP verification.
Remove obsolete HTML when retiring pages. Do not edit generated HTML by hand.

The manual describes Astrocrab 0.6.3. The help of every command is captured from the build named by the integration. `--release PUBLIC_BINARY`
prints the commands that are new and the ones whose help changed since that public build. The short description of local omits the
transit-specific TOI copy. Region advertises two unusable kinds through its shared enum. The reference calls these out explicitly.
The structural schema lives in site/manual/records.schema.json and is maintained directly.

The first FITS, field.fits, is synthetic: 192 × 160 pixels, TAN projection, header `OBJECT = 'Synthetic stars for offline practice'`. It holds no survey data, so it needs no credit.

The second FITS, sky.fits, is an unmodified 256 × 256 r-band cutout from
[Legacy Surveys / D. Lang (Perimeter Institute)](https://www.legacysurvey.org/viewer/fits-cutout?ra=150.1&dec=2.2&layer=ls-dr10&pixscale=0.262&size=256&bands=r).
Preserve the visible credit and the [terms](https://www.legacysurvey.org/acknowledgment/).
The home page quotes the image header summary, detection stderr and excerpts
from the public CLI lookups. The offline checks compare the rendered FITS
examples and both CSV rows with the release executable. For a live refresh,
run these separately from site/ using the public build.

```sh
astrocrab find 'SN 2023ixf' --partial 0
astrocrab look 150.1056981 +2.1931705 --error 0.3 --partial 0
```

Record the date, resolver, first classification, separation and any missing
catalogues. Keep the two examples distinct and update the links between the
home tutorial and docs/manual/workflow.md together. Results can change.

## Browser checks

`scripts/site-browser-check.cjs` serves `site/` on 127.0.0.1 and drives a real Chromium at 360, 768 and 1280 pixels over 21 pages: axe
(WCAG 2 A and AA and best practice), no italic, no horizontal overflow, no console error, no request outside the local server, the copy
button, the seven download links, the offline example and its policy. See its header for the variables. It needs Playwright core, an
axe-core build and a Chromium that you point it at.

## Synchronise with a new CLI build

1. Build the binary. `astrocrab --version` must print 0.6.3 and `astrocrab view --help` the options of that build. Keep a verified copy of the binary for the whole run.
2. `python scripts/manual.py --capture "$BIN"`, review `git diff docs/manual/help.json`, regenerate and look at `git diff --stat site/manual`.
3. Pages that carry options or keys by hand: `docs/view.md`, `docs/manual/desktop.md`, the `view` entry of `docs/manual/commands.json`, `docs/manual/release-notes.md`.
4. The saved example `site/examples/view/sky.html` is made from a page that this binary writes for `site/sky.fits` with a saved field catalogue and a saved identify report (their dates stay as they were);
   run `python3 scripts/example-view.py PAGE.html` to add the credit footer.
5. The reader tables come from `scripts/readers_table.py STUDY.csv`.
6. Re-run the checks above and `scripts/site-browser-check.cjs`.
