## Follow a request

Start in `src/main.rs`. Clap parses the command and dispatches local streams, TNS import, detection, cutouts and the viewer before the shared Tokio runtime. The other paths load source definitions and open the engine. Follow one position through these modules.

| Boundary | Code and invariant |
|---|---|
| Input | geo validates coordinates and moves stars. fits reads WCS through crabfits. table selects columns and uncertainty units. resolve turns a name into a position. |
| Scheduling | engine groups fields, shares compatible requests and runs backups. unknown settles detections by stages. region filters by source capability. |
| Transport | net limits requests, trace records attempts, votable validates returned tables and skybot handles moving objects. registry and sweep extend the search. |
| Decision | model crosses rows and decides the verdict before filtering. host ranks galaxies independently. Avoid turning parser failures into empty results. |
| Persistence | store manages SQLite and check history. local and archive refresh copies. bulk and transits read snapshots. past handles TNS history and ephemeris compares signals. |
| Pixels | detect separates background, filtering, segmentation and measurement. Development cutout separates panel projection, survey requests and PNG drawing. |

Read [design decisions](design.html) and the [FITS reader](crabfits.html) before changing contracts. The code is [MIT licensed](https://github.com/Adrihp06/astrocrab/blob/v0.7.12/LICENSE). Credit catalogue authors separately.

## Test a change

Install stable Rust with rustfmt and Clippy. From the matching checkout run the Linux CI commands. The recorded-answer tests can run offline once dependencies are cached. Cargo may need the network to fetch them first.

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo test --locked -p crabfits
```

The last command also runs on Windows and macOS in CI. For a smaller loop use `cargo test --locked --test tables`, or target failures, known_at, local_match, local_transits, detect, unknown or development cutout. Document fixture provenance under tests/samples. Include malformed, empty and successful answers. Keep live requests separate from regression tests.

## Reproduce measurements

For the [viewer comparison](view.html#reproduce-a-two-night-example), run `python3 scripts/check-view-photometry.py ./target/release/astrocrab exercise` with NumPy and Astropy. Supply a new directory. This exercises solve, field and view offline, checks flux with a finer aperture grid, compares one and four threads, and verifies that the input FITS files are unchanged. The browser test `scripts/check-comparison-session.cjs` takes the resulting HTML and a second comparison as inputs.

For the [catalogue study](benchmark.html), use Python 3 and the intended release executable on PATH. This obtains reference data and sends positions online. Keep inputs, seed, binary revision, time and failed sources with the score.

```sh
python3 scripts/benchmark.py sample truth.json positions.csv
astrocrab batch positions.csv > answers.jsonl
python3 scripts/benchmark.py score truth.json answers.jsonl
```

Keep tuning and evaluation galaxies separate. The [host split](hosts.html) is spent. A new rule needs a fresh blinded test. Compare rules on identical recorded responses before repeating any live survey.

For [detection](detect.html#how-well-it-finds), see scripts/detect_benchmark.py. Use Python 3.11+, NumPy, SciPy and Astropy with ASTROCRAB, GNUASTRO, SEXTRACTOR and WORK configured. Use made for synthetic tests, quality for injected sources and negative frames, outside for an online comparison and speed for timing. Record CPU limits, threads, image units and input density. Read the [cutout timings](cutout.html#time) for sampling differences.

## Keep sources healthy

Check a changed definition against known and empty positions and inspect [failures](operations.html#troubleshooting). The supplied user service expects ~/.cargo/bin/astrocrab. Review the unit and timer before installing them under ~/.config/systemd/user. It rotates 100 registry checks, accepts exit 3 and leaves quarantine visible as a failure.

```sh
mkdir -p ~/.config/systemd/user
cp systemd/astrocrab-check.* ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now astrocrab-check.timer
```

The separate scripts/daily-check.sh requires authenticated gh, jq and ASTROCRAB_ISSUES_REPO. It can open and close GitHub issues. ASTROCRAB_BIN and ASTROCRAB_ROTATE override defaults. Use plain check for local diagnostics.

## Refresh this manual

Edit the Markdown in `docs` and `docs/manual`. Run `scripts/manual.py --capture DESKTOP --capture-server SERVER` and then `--verify DESKTOP --verify-server SERVER` on the same pair of builds. The server and desktop executables have different top-level and viewer help. See `docs/site.md` for the offline checks and [the science scripts](../scripts/science/) for reproducing the field results.

## Releases

`.github/workflows/release.yml` builds seven archives, named exactly as in the [install guide](install.html). A push to main or to a `release/**` branch runs the whole workflow as a dry run; only a pushed `v*` tag publishes, with `contents: write` on the publish job alone. The `musl` builds are the server flavour; the others use `--features desktop`.

- `scripts/package.sh TARGET BIN_DIR OUT` packs one archive. `scripts/check-package.sh ARCHIVE [desktop]` checks it as a user meets it: layout, `--version` against Cargo.toml, `--help`, an offline `identify` from a saved answer and `view --html --no-open` under CI. `scripts/check-release.sh DIR` checks the published set and writes `SHA256SUMS`.
- The real window is tested apart, in the `window` job, under Xvfb on the two Linux desktop archives (`scripts/check-window.sh`). The other platforms build and run the command line only.
- A `cargo-install` job installs both flavours and runs them.
- Linux GNU archives are built on Ubuntu 22.04 so they load on glibc 2.35 or newer.
