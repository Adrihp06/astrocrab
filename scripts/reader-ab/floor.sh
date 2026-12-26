#!/usr/bin/env bash
# Cost decomposition on one fixed CPU: fresh 64 MiB vector touched once (touch), only the system reads (preadNNN, KiB chunks),
# full read into a new vector (full), full read into a reused vector (into). Interleaved rounds; prints p50 of reps>=1 per round.
# usage: floor.sh FILE_I16 [CPU] [ROUNDS]     Needs $P95/bin/reader-ab-ref
P95=${P95:-$HOME/.cache/astrocrab-community/p95}; F=$1; CPU=${2:-12}; R=${3:-5}
for r in $(seq $R); do
  for m in touch pread64 pread256 pread1024 full into; do
    v=$(taskset -c $CPU "$P95/bin/reader-ab-ref" "$F" 15 $m | grep -v '^#' | tail -n +3 | cut -d, -f2 | sort -n | sed -n 7p)
    echo "round $r mode $m p50_ns $v"
  done
done
