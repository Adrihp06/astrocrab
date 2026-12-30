#!/usr/bin/env bash
# Pack one release archive: scripts/package.sh TARGET BIN_DIR [OUT_DIR]
# TARGET is a Rust triple. BIN_DIR holds the built astrocrab (or astrocrab.exe).
# Writes OUT_DIR/astrocrab-TARGET.tar.gz (.zip for Windows) holding one folder
# astrocrab-TARGET/ with the program, README.md and LICENSE.
set -euo pipefail
target=${1:?target}; bin_dir=${2:?bin dir}; out=${3:-.}
root=$(cd "$(dirname "$0")/.." && pwd)
name="astrocrab-$target"
tmp=${TMPDIR:-${RUNNER_TEMP:-$HOME/.cache}}; mkdir -p "$tmp"
work=$(mktemp -d "$tmp/pack.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir "$work/$name"
cp "$root/README.md" "$root/LICENSE" "$work/$name"
# The desktop build embeds DejaVu Sans and egui fonts. Keep the same three files for every target.
printf '\nDejaVu Sans (desktop builds only)\n\n' >> "$work/$name/LICENSE"
cat "$root/assets/fonts/LICENSE-DejaVu.txt" >> "$work/$name/LICENSE"
printf "\n" >> "$work/$name/LICENSE"
cat "$root/assets/fonts/LICENSE-epaint.txt" >> "$work/$name/LICENSE"
chmod 755 "$work/$name"; chmod 644 "$work/$name/README.md" "$work/$name/LICENSE"
mkdir -p "$out"; out=$(cd "$out" && pwd)
if [[ $target == *windows* ]]; then
  cp "$bin_dir/astrocrab.exe" "$work/$name"
  (cd "$work" && 7z a -tzip "$(cygpath -m "$out/$name.zip" 2>/dev/null || echo "$out/$name.zip")" "$name" >/dev/null)
else
  cp "$bin_dir/astrocrab" "$work/$name"
  chmod 755 "$work/$name/astrocrab"
  tar -C "$work" -czf "$out/$name.tar.gz" "$name"
fi
echo "packed $name"
