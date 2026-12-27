#!/bin/sh
# Builds the review package of the site from the committed tree: the public archive, the notes and the checks' results.
#   sh scripts/review-package.sh OUTDIR SHOTS_DIR RESULTS_DIR
# OUTDIR is created (for example ~/astrocrab-review/community-0.7.0). SHOTS_DIR holds the PNGs of scripts/site-browser-check.cjs,
# RESULTS_DIR holds site-browser-results.json and the logs. Nothing here is pushed or published.
set -eu
out=$1 shots=$2 results=$3
cd "$(dirname "$0")/.."
rev=$(git rev-parse --short HEAD)
mkdir -p "$out/screenshots" "$out/results"
git archive --format=tar.gz -o "$out/astrocrab-site-$rev.tar.gz" HEAD:site
cp "$shots"/*.png "$out/screenshots/"
find "$results" -maxdepth 1 -type f -exec cp {} "$out/results/" \;
cp docs/site.md "$out/SITE-BUILD-AND-SYNC.md"
cp docs/deploy.md "$out/DEPLOY-AND-VERIFY.md"
git log --oneline v0.6.3..HEAD > "$out/COMMITS.txt"
(cd "$out" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS)
echo "package of $rev in $out"
