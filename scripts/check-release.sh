#!/usr/bin/env bash
# The folder must hold exactly the published files; this writes SHA256SUMS and checks it.
#   scripts/check-release.sh DIR
set -euo pipefail
cd "${1:?dir}"
want="astrocrab-aarch64-apple-darwin.tar.gz astrocrab-aarch64-unknown-linux-gnu.tar.gz astrocrab-aarch64-unknown-linux-musl.tar.gz astrocrab-x86_64-apple-darwin.tar.gz astrocrab-x86_64-pc-windows-msvc.zip astrocrab-x86_64-unknown-linux-gnu.tar.gz astrocrab-x86_64-unknown-linux-musl.tar.gz"
have=$(ls astrocrab-* | sort | tr '\n' ' ')
[[ "$have" == "$want " ]] || { echo "files differ: $have" >&2; exit 1; }
sha256sum astrocrab-* > SHA256SUMS
sha256sum -c SHA256SUMS
