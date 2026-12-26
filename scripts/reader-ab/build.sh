#!/usr/bin/env bash
# Build the reference harness (crabfits taken from revision REF, default HEAD) and the candidate harness (this worktree) with identical flags.
# Output: $P95/bin/reader-ab-ref and $P95/bin/reader-ab-cand (P95 defaults to ~/.cache/astrocrab-community/p95; set it to any writable folder).
# Optional: READER_AB_CPUS="12,13,14,15" (default) is the CPU list the build is pinned to with taskset; set it to another list for
# your machine, or to the empty string to build without taskset. READER_AB_JOBS (default 4) is CARGO_BUILD_JOBS.
# It stops at the first failure: a failed cargo never leaves an old binary copied as if it were new.
set -euo pipefail
P95=${P95:-$HOME/.cache/astrocrab-community/p95}
REF=${REF:-HEAD}
CPUS=${READER_AB_CPUS-12,13,14,15}
HERE=$(cd "$(dirname "$0")/../.." && pwd)
export CARGO_BUILD_JOBS=${READER_AB_JOBS:-4}
mkdir -p "$P95/bin"
rm -rf "$P95/ref-src" && mkdir -p "$P95/ref-src/scripts"
git -C "$HERE" archive "$REF" crabfits | tar -x -C "$P95/ref-src"
cp -r "$HERE/scripts/reader-ab" "$P95/ref-src/scripts/"
build() { # source-folder name
  rm -f "$P95/bin/reader-ab-$2"
  local pin=()
  [ -n "$CPUS" ] && pin=(taskset -c "$CPUS")
  (cd "$1/scripts/reader-ab" && CARGO_TARGET_DIR="$P95/target/$2" "${pin[@]}" cargo build --release --locked)
  cp "$P95/target/$2/release/reader-ab" "$P95/bin/reader-ab-$2"
}
build "$P95/ref-src" ref
build "$HERE" cand
sha256sum "$P95/bin/"reader-ab-*
