# Deploying and verifying the 0.6.3 site

The site is static: files, no server code, no environment variables. Production serves exactly `site/` of the public commit.

## Check the commit before deploying

1. Take the commit that will be public and the 0.6.3 desktop binary built from it. `astrocrab --version` must print 0.6.3.
2. `python scripts/manual.py --verify "$BIN"` (the help of the manual must equal the binary's), then regenerate and `git diff --exit-code -- site/manual`.
3. `python scripts/check-manual.py --urls`, `sh scripts/check-site.sh` with the same binary, and `scripts/site-browser-check.cjs` (see docs/site.md).
4. Re-run the commands printed on the guide, examples and release-notes pages with that binary and compare the text.
5. `git archive --format=tar.gz -o astrocrab-site.tar.gz HEAD:site`, extract it into an empty document root with `index.html` as the directory index, HTTPS, Python files as
   static downloads, CGI off. Keep the existing URLs (`/manual/*.html`, `sky.fits`, `field.fits`, `sources.csv`, `field.reg`, `regions_ds9.py`).

## After the release is published

```sh
gh release view v0.6.3 --repo Adrihp06/astrocrab --json assets --jq '.assets[].name' | sort
# expect the seven archives and SHA256SUMS:
#   astrocrab-aarch64-apple-darwin.tar.gz, astrocrab-aarch64-unknown-linux-gnu.tar.gz, astrocrab-aarch64-unknown-linux-musl.tar.gz,
#   astrocrab-x86_64-apple-darwin.tar.gz, astrocrab-x86_64-pc-windows-msvc.zip, astrocrab-x86_64-unknown-linux-gnu.tar.gz,
#   astrocrab-x86_64-unknown-linux-musl.tar.gz, SHA256SUMS
python3 scripts/check-manual.py --urls | grep 'github.com/Adrihp06/astrocrab' | grep 'v0.6.3' | while read u; do curl -sIL -o /dev/null -w "%{http_code} $u\n" "$u"; done
# every line must say 200 (the downloads, the tag pages and the files of docs/ and scripts/readers/ that the reader page links)
curl -fLO https://github.com/Adrihp06/astrocrab/releases/download/v0.6.3/SHA256SUMS
# download one archive, then: sha256sum -c --ignore-missing SHA256SUMS
cargo install --git https://github.com/Adrihp06/astrocrab --tag v0.6.3 --locked astrocrab                      # server
cargo install --git https://github.com/Adrihp06/astrocrab --tag v0.6.3 --locked --features desktop astrocrab   # desktop
astrocrab --version                      # 0.6.3
astrocrab view sky.fits --help
```

On the deployed site open `/`, `/manual/`, `/manual/guide.html`, `/manual/desktop.html`, `/manual/readers.html` and `/examples/view/sky.html`. Check that the SHA-256 of
`sky.fits`, `field.fits` and the files under `examples/` equal those of the commit, and run the install snippets of `manual/install.html` in a clean shell on Linux and macOS and the PowerShell one on Windows.
The window itself is to be exercised on each desktop platform.
