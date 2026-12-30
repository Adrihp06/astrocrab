# Check the source packages offline

Run these checks in a clean checkout with a recent Rust toolchain, Python 3.12 or
later, the [desktop build prerequisites](view-native.md) and a Cargo cache that
already contains the locked dependencies for this host. The full check uses
Cargo's workspace packaging support and was developed with Cargo 1.100.

```sh
python3 scripts/check-crates.py
```

[The check](../scripts/check-crates.py) runs
`cargo package --workspace --all-features --offline --locked`. Cargo builds both
archives, including the native viewer, using a temporary local registry for
the workspace dependency. Look in `$CARGO_TARGET_DIR/package` (by default
`target/package`) for the two `.crate` files. The check prints their SHA-256
digests. A missing cached dependency stops the check.

The script extracts fresh copies in a temporary directory, verifies the
licenses and manifests, and compares the SHA-256 of the reader archive with
the checksum in the packaged CLI lockfile. It runs the packaged reader tests
with and without runtime dispatch. Then it installs the default and desktop
CLIs under separate temporary roots with `cargo install --path`,
`--debug --offline --locked`. For those installs only, a Cargo path patch
points to the extracted reader. The script removes the matching registry
source and checksum from the **temporary copy** of the CLI lockfile. All
versions stay locked. It checks each installed version and viewer mode and
writes a local HTML page from [the example FITS image](../site/sky.fits).
The check builds in a temporary directory inside `target/package`. This keeps
the server and desktop installs from replacing `target/debug/astrocrab` while
workspace tests use it. Allow space for a separate desktop debug build. Only
after both checks pass does it move the two archives into the output directory.
The temporary build, installs and sources are removed on exit.

## What to check in the repository

Cargo can warn that it has skipped test and example targets. The archives
deliberately leave out the website, survey data, test fixtures and development
tools. Some CLI unit tests also include fixtures at compile time. Run the
complete tests from the corresponding checkout with its original lockfile.

```sh
cargo test --workspace --offline --locked
cargo test -p crabfits --no-default-features --offline --locked
cargo test -p astrocrab --features desktop --lib --test view --offline --locked
```

Cargo's offline flag covers dependency resolution. Tests may use local mock
servers. The archive install check keeps catalogue access off and does not
exercise a native window, other platforms or release optimisations.
[Binary packaging](../scripts/package.sh) keeps the MIT notice and appends
the [DejaVu](../assets/fonts/LICENSE-DejaVu.txt) and
[egui font notices](../assets/fonts/LICENSE-epaint.txt) to the distributed
LICENSE. [The archive check](../scripts/check-package.sh) checks that file.
Recheck those notices against the enabled fonts whenever epaint or its
features change. Keep the notices with any binary you redistribute.

## Before a future release

1. Decide whether the reader changed. Set its own version in
   [crabfits/Cargo.toml](../crabfits/Cargo.toml) and the compatible
   `dependencies.crabfits.version` in [Cargo.toml](../Cargo.toml). Keep the
   local path for workspace builds. Set the CLI version independently.
2. Update the workspace lockfile locally, review the dependency changes,
   commit the intended changes and run the checks above. Cargo uses the
   version requirement alone in the exported manifest.
3. Separately review name availability, ownership, third-party notices,
   documentation links and the final artifacts before any publication.
   The reader must be available to registry clients before the CLI can
   depend on it there. The offline checks give no evidence of registry
   availability, permission to publish, or successful remote installation.

## Citation and archival review

[CITATION.cff](../CITATION.cff) describes the project. Record the version
from `astrocrab --version` or the exact commit alongside the citation. Cite
the relevant data providers separately. [.zenodo.json](../.zenodo.json) is a
draft for a future software archive. Both use the public alias on the
[MIT notice](../LICENSE). Confirm the credited creators and their preferred
names before a deposit. Check both records against the schemas accepted at
that time, compare the release version, date and source revision, and review
the rights to every included dataset. Add persistent identifiers only after
assignment.

For a possible Astrophysics Source Code Library (ASCL) entry, prepare a
stable public source link, author credits, a concise account of the
astronomical methods, the license and documentation, and a reference to
a refereed paper that actually used the software. Verify the current ASCL
criteria and check for an existing entry before proposing one. The
[validation notes](science-validation.md) describe local evidence. No
qualifying publication, ASCL record or DOI is claimed here.

The local package checks require no connection to a registry, archive or indexing service.
Any submission or service integration is a separate decision.
