#!/usr/bin/env bash
# Build the reference harness (crabfits taken from revision REF, default HEAD) and the candidate harness (this worktree) with identical flags.
# Output: $P95/bin/reader-ab-ref and $P95/bin/reader-ab-cand (P95 defaults to ~/.cache/astrocrab-community/p95; set it to any writable folder).
# Optional: READER_AB_CPUS="12,13,14,15" (default) is the CPU list the build is pinned to with taskset; set it to another list for
# your machine, or to the empty string to build without taskset. READER_AB_JOBS (default 4) is CARGO_BUILD_JOBS.
# The output pair is replaced only after both builds succeed. Use REF=v0.6.3 for the published control.
set -euo pipefail
P95=${P95:-$HOME/.cache/astrocrab-community/p95}
REF=${REF:-HEAD}
CPUS=${READER_AB_CPUS-12,13,14,15}
HERE=$(cd "$(dirname "$0")/../.." && pwd)
export CARGO_BUILD_JOBS=${READER_AB_JOBS:-4}
mkdir -p "$P95/bin"
P95=$(cd "$P95" && pwd)
stage=$(mktemp -d "$P95/build.XXXXXXXX")
trap 'rm -r -- "$stage"' EXIT
mkdir -p "$stage/scripts/reader-ab"
git -C "$HERE" archive "$REF" crabfits | tar -x -C "$stage"
cp -r "$HERE/scripts/reader-ab/"{src,Cargo.toml} "$stage/scripts/reader-ab/"
# Run the same measurement code against each reader's own locked dependencies.
if git -C "$HERE" cat-file -e "$REF:scripts/reader-ab/Cargo.lock" 2>/dev/null; then
  lock_ref=$REF
else
  # Early revisions predate the harness. Use its first published lock file.
  lock_ref=v0.6.3
fi
git -C "$HERE" show "$lock_ref:scripts/reader-ab/Cargo.lock" > "$stage/scripts/reader-ab/Cargo.lock"
build() { # source-folder name
  local pin=()
  [ -n "$CPUS" ] && pin=(taskset -c "$CPUS")
  (cd "$1/scripts/reader-ab" && CARGO_TARGET_DIR="$stage/target/$2" "${pin[@]}" cargo build --release --locked)
}
build "$stage" ref
build "$HERE" cand
for variant in ref cand; do
  mv "$stage/target/$variant/release/reader-ab" "$P95/bin/reader-ab-$variant"
done
sha256sum "$P95/bin/"reader-ab-{ref,cand}
