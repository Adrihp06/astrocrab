#!/bin/bash
# Application test: real Siril (official AppImage) GUI under Xvfb, `show -list=MARKS.csv` typed in its console.
# Usage: scripts/interchange_siril.sh WORKDIR IMAGE.fits MARKS.csv     (WORKDIR must be new or yours: everything is written there)
# Needs, already in WORKDIR (made by hand the first time, see docs/interchange.md "What was run"):
#   ext/squashfs-root   Siril-1.4.6-x86_64.AppImage --appimage-extract
#   AppRun2             the AppRun with HERE=<ext/squashfs-root>, GDK_PIXBUF_MODULE_FILE, FONTCONFIG_FILE and XDG_DATA_DIRS changed to
#                       private copies: fonts (the AppImage has none: without them its window is 32767 pixels high and black), a
#                       compiled shared-mime-info database (without it GTK cannot name a PNG/SVG and Siril aborts at start) and Adwaita
#   Xvfb-local, xenv.sh an unprivileged Xvfb (patched to find ./xkbcomp) and xdotool with its libraries; DISPLAY=:86
# Siril's console completes the first word as you type ("show" became "showow"): a leading space and one key at a time avoid it.
set -eu
W=$1; IMG=$2; CSV=$3
. "$W/xenv.sh"
cd "$W/work"
(env -i PATH=/usr/bin:/bin DISPLAY=:86 HOME="$W/home" TMPDIR="$W/tmp" NO_AT_BRIDGE=1 taskset -c 10,11 "$W/AppRun2" >"$W/siril-gui.log" 2>&1 & echo $! >"$W/siril.pid")
sleep 12
type_cmd() {   # type_cmd TEXT: click the command line, type one key at a time, Return
  xdotool mousemove 660 669 click 1; sleep 0.3; xdotool key ctrl+a BackSpace
  local t=$1 i; for ((i=0;i<${#t};i++)); do xdotool type --delay 0 -- "${t:i:1}"; sleep 0.12; done
  sleep 0.5; xdotool key Return; sleep 3
}
type_cmd " cd $(dirname "$IMG")"
type_cmd " load $(basename "$IMG")"
type_cmd " show -list=$CSV"
xwd -root -display :86 -out "$W/s.xwd" && python3 -I "$W/xwd2png.py" "$W/s.xwd" "$W/siril-show.png" && rm "$W/s.xwd"
# only our own process, by the PID recorded at start
P=$(cat "$W/siril.pid"); ps -o args= -p "$P" | grep -q "$W" && kill "$P"
echo "screenshot: $W/siril-show.png (console lines: 'Running command: show' ... 'N objects found in the image')"
