# Preparing a site release

The public site is the static `site/` tree of the release. Serve the exported files over HTTPS. The [build notes](site.md) cover the inputs, the local preview and example credits.

## Before publishing

1. Build both configurations from the same commit with a locked Cargo graph. Check the version and run the complete command suites. Run `scripts/check-package.sh` against each target. Exercise the desktop window separately.
2. Follow [the manual checks](site.md#regenerate-and-verify-the-manual) using the desktop and server binaries. Regenerating must leave `site/` unchanged. Keep fresh downloads out of the web root.
3. Check the frozen 0.7.0 experiment against its tagged source with `python3 scripts/science/check-sources.py --historical`. Run `scripts/science/report.py --check` and `scripts/check-records.py BIN`. Review [the observing results](science-validation.md). Run `scripts/site-browser-check.cjs` locally with Playwright, Chromium and axe. The header of each script lists its inputs.
4. The dry run on a `release/` branch must build exactly the seven archives, verify the two Cargo configurations and open the Linux and macOS desktop windows. Once the release commit is on the main branch, publish its matching version tag.
5. Inspect the release. Download the seven archives and SHA256SUMS to a separate directory. Run `sha256sum -c SHA256SUMS` there. Recheck the binaries and the Cargo installation lines. Check the links printed by `scripts/check-manual.py --urls`, including the tagged documentation.

## Deploy and check

Export the exact tagged tree to an empty directory.

```sh
tag="v$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
git archive --format=tar.gz -o site.tar.gz "$tag:site"
mkdir public
tar -xzf site.tar.gz -C public
```

Publish only the contents of `public/` to the Astrocrab project. Keep the previous deployment available until checks finish. From the same checkout run

```sh
python3 scripts/check-public.py public --out deployed-files.json
```

The check compares each public response byte for byte with the exported file, including the static HTML viewer examples, the ZIP of practice images and the JSON schema. It follows HTTPS redirects on the project domain. Open the canonical home page, the manual, the single-image tutorial and the five-frame exercise in a browser. Check internal navigation, the download and a complete offline run from the downloaded files. Record issues with third-party links independently of the website's own status.
