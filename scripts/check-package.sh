#!/usr/bin/env bash
# Check a packed archive the way a user meets it, with nothing from the build tree:
#   scripts/check-package.sh ARCHIVE [desktop]
# Layout, then --version, --help, an offline identify and the view page from the
# extracted program.
# ASTROCRAB_WINDOW_ARGS, if set and "desktop" is given, opens the window (under Xvfb when
# there is no display, so Linux only) and checks that it draws: scripts/check-window.sh.
# @SKY@ stands for the sample image.
set -euo pipefail
archive=$(cd "$(dirname "${1:?archive}")" && pwd)/$(basename "$1")
kind=${2:-server}
root=$(cd "$(dirname "$0")/.." && pwd)
base=$(basename "$archive"); name=${base%.tar.gz}; name=${name%.zip}
tmp=${TMPDIR:-${RUNNER_TEMP:-$HOME/.cache}}; mkdir -p "$tmp"
work=$(mktemp -d "$tmp/check.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir "$work/x"
case $archive in
  *.zip) 7z x -y "-o$(cygpath -m "$work/x" 2>/dev/null || echo "$work/x")" "$(cygpath -m "$archive" 2>/dev/null || echo "$archive")" >/dev/null ;;
  *) tar -C "$work/x" -xzf "$archive" ;;
esac
exe=astrocrab; [[ $name == *windows* ]] && exe=astrocrab.exe
dir="$work/x/$name"
# Exactly one top folder with exactly these three files.
[[ $(ls "$work/x") == "$name" ]] || { echo "top level is not just $name" >&2; exit 1; }
[[ $(ls "$dir" | sort | tr '\n' ' ') == "$(printf '%s\n' LICENSE README.md "$exe" | sort | tr '\n' ' ')" ]] \
  || { echo "unexpected contents: $(ls "$dir")" >&2; exit 1; }
# Verify both the project license and the complete notice for the embedded fonts.
{
  cat "$root/LICENSE"
  printf '\nDejaVu Sans (desktop builds only)\n\n'
  cat "$root/assets/fonts/LICENSE-DejaVu.txt"
  printf "\n"
  cat "$root/assets/fonts/LICENSE-epaint.txt"
} | cmp - "$dir/LICENSE"
bin="$dir/$exe"
# Modes as a user gets them (Unix archives): program 755, text files 644.
if [[ $exe == astrocrab ]]; then
  [[ $(stat -c %a "$bin" 2>/dev/null || stat -f %Lp "$bin") == 755 ]] || { echo "astrocrab is not mode 755" >&2; exit 1; }
  for f in README.md LICENSE; do
    [[ $(stat -c %a "$dir/$f" 2>/dev/null || stat -f %Lp "$dir/$f") == 644 ]] || { echo "$f is not mode 644" >&2; exit 1; }
  done
fi
# GNU timeout is missing on macOS: a watchdog on our own child stands in for it.
limited() {
  local secs=$1; shift
  if command -v timeout >/dev/null; then timeout "$secs" "$@"; return; fi
  if command -v gtimeout >/dev/null; then gtimeout "$secs" "$@"; return; fi
  "$@" & local pid=$! flag="$work/timedout.$!"
  ( sleep "$secs"; kill "$pid" 2>/dev/null && : > "$flag" ) & local dog=$!
  local rc=0; wait "$pid" || rc=$?
  kill "$dog" 2>/dev/null || true
  [[ -e $flag ]] && return 124
  return "$rc"
}
export ASTROCRAB_DATA="$work/data" CI=1
mkdir "$ASTROCRAB_DATA" "$work/run"
want=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
[[ $("$bin" --version | tr -d '\r') == "astrocrab $want" ]] || { echo "--version is not astrocrab $want" >&2; exit 1; }
"$bin" --help | grep -q 'view' || { echo "--help lacks view" >&2; exit 1; }
"$bin" sources --json | grep -q '"simbad"'
# identify from a saved answer: no network.
"$bin" identify "$root/site/sky.fits" --pixel 50 35 --replay "$root/tests/samples/identify_d6_answer.json" \
  --report "$work/run/d6.json" >/dev/null
test -s "$work/run/d6.json"
# view writes its page, never opens a browser in CI and asks nothing; it must not hang.
html=()
"$bin" view --help | grep -q -- '--html' && html=(--html)
limited 120 "$bin" view "$root/site/sky.fits" ${html[@]+"${html[@]}"} --no-open -o "$work/run/sky.view.html" >/dev/null
grep -q '<html' "$work/run/sky.view.html"
if [[ -n ${ASTROCRAB_WINDOW_ARGS:-} && $kind == desktop ]]; then
  # shellcheck disable=SC2206
  args=(${ASTROCRAB_WINDOW_ARGS//@SKY@/$root/site/sky.fits})
  if [[ -n ${DISPLAY:-} ]]; then
    "$root/scripts/check-window.sh" "$bin" "${args[@]}"
  else
    # Leave room for the entire 1280x800 window, including any offset.
    # XGetImage requires the requested rectangle to fit on screen.
    WINIT_X11_SCALE_FACTOR=1 xvfb-run -a -s "-screen 0 1920x1200x24 -nolisten tcp" "$root/scripts/check-window.sh" "$bin" "${args[@]}"
  fi
fi
echo "ok $base"
