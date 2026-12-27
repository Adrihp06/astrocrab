#!/usr/bin/env bash
# Open the native viewer on a display that is already running (Xvfb) and check that it draws:
#   DISPLAY=:99 scripts/check-window.sh BIN ARGS...
# Passes when, within 40 s, a dump of the window titled Astrocrab View shows drawn content (check-window.py), and
# the window is then closed with SIGTERM and says nothing like a crash. Needs xwd, xwininfo and python3.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
tmp=${TMPDIR:-${RUNNER_TEMP:-$HOME/.cache}}; mkdir -p "$tmp"
work=$(mktemp -d "$tmp/window.XXXXXX")
pid=""
cleanup() { [[ -n $pid ]] && kill "$pid" 2>/dev/null || true; rm -r -- "$work"; }
trap cleanup EXIT
export LIBGL_ALWAYS_SOFTWARE=1 CI=true
"$@" >"$work/out" 2>"$work/err" &
pid=$!
drawn=no
for _ in $(seq 1 40); do
  sleep 1
  kill -0 "$pid" 2>/dev/null || { echo "the window program ended on its own"; cat "$work/err" >&2; exit 1; }
  # A preview is deliberately read-only. Require the measured view and its
  # final texture before accepting a screen capture.
  grep -q 'the window is ready' "$work/err" || continue
  # The window of the viewer itself, by its title; the rest of the screen is Xvfb's black.
  id=$(xwininfo -root -tree | sed -n 's/^ *\(0x[0-9a-f]*\) "Astrocrab View.*/\1/p' | head -1)
  [[ -n $id ]] || continue
  # The title can exist before X11 maps the window. Capture only a viewable
  # window, and retry if its geometry changes between the two X11 requests.
  LC_ALL=C xwininfo -id "$id" >"$work/geometry" 2>"$work/capture.err" || continue
  grep -q 'Map State: IsViewable' "$work/geometry" || continue
  # Read the displayed pixels in the window rectangle from the Xvfb screen.
  if ! xwd -screen -id "$id" -silent -out "$work/dump.xwd" 2>"$work/capture.err"; then
    cat "$work/capture.err" >&2
    continue
  fi
  if python3 -I "$here/check-window.py" "$work/dump.xwd"; then drawn=yes; break; fi
done
if [[ $drawn != yes ]]; then
  echo "nothing was drawn in 40 s" >&2
  [[ ! -s $work/geometry ]] || cat "$work/geometry" >&2
  [[ ! -s $work/capture.err ]] || cat "$work/capture.err" >&2
  cat "$work/err" >&2
  exit 1
fi
kill "$pid"
rc=0; wait "$pid" || rc=$?
pid=""
[[ $rc == 0 || $rc == 143 ]] || { echo "closing it gave status $rc" >&2; exit 1; }
if grep -Eqi 'panicked|segmentation|fatal' "$work/err"; then
  echo "the window wrote errors:" >&2; cat "$work/err" >&2; exit 1
fi
echo "window drawn and closed cleanly"
