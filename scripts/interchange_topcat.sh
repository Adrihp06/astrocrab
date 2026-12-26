#!/bin/sh
# Application test: real TOPCAT (and Aladin) under Xvfb, driven only through SAMP by `astrocrab samp`.
# usage: scripts/interchange_topcat.sh WORKDIR     (WORKDIR = ~/.cache/astrocrab-work/stage-6, with the extracted
#        packages made by scripts/interchange_tools.sh: root-topcat, root-aladin, py (venv with pillow), Xvfb-local)
# Only the processes started here are ended, by the PID written in WORKDIR/pids and after checking its command line.
set -eu
REPO="$(cd "$(dirname "$0")/.." && pwd)"; W="$1"; OUT="$W/out"; A="${ASTROCRAB:-astrocrab}"
mkdir -p "$OUT"; : > "$W/pids"
export DISPLAY=:77
started() { echo "$1 $2" >> "$W/pids"; }
stop_mine() {   # never by name: only PIDs recorded above whose command line still contains the recorded marker
    while read -r pid marker; do
        if [ -r "/proc/$pid/cmdline" ] && tr '\0' ' ' < "/proc/$pid/cmdline" | grep -qF -- "$marker"; then kill "$pid" 2>/dev/null || true; fi
    done < "$W/pids"
}
trap stop_mine EXIT
if [ ! -S /tmp/.X11-unix/X77 ] && ! [ -e "$W/xvfb.running" ]; then
    . "$W/env.sh"; (cd "$W" && ./Xvfb-local :77 -screen 0 1280x900x24 -xkbdir /usr/share/X11/xkb -nolisten tcp >xvfb.log 2>&1 & echo $! > "$W/xvfb.pid")
    sleep 2; started "$(cat "$W/xvfb.pid")" "Xvfb-local :77"
fi
JAVA="$W/root-topcat/usr/lib/jvm/java-21-openjdk-amd64/bin/java"
LOCK="$W/home-topcat/.samp"; rm -f "$LOCK"
FONTCONFIG_FILE="$HOME/.config/fontconfig/fonts.conf" LD_LIBRARY_PATH="$W/root-topcat/usr/lib/x86_64-linux-gnu:$W/root-topcat/usr/lib" HOME="$W/home-topcat" "$JAVA" -Duser.home="$W/home-topcat" -Xmx1g -jar "$W/root-topcat/usr/share/java/starlink-topcat.jar" >"$W/topcat.log" 2>&1 &
started $! "starlink-topcat.jar"
for i in $(seq 1 60); do [ -s "$LOCK" ] && break; sleep 1; done
[ -s "$LOCK" ] || { echo "FAIL: TOPCAT did not start a SAMP hub in 60 s" >&2; exit 1; }
cd "$W/gn" 2>/dev/null || cd "$W"
"$A" annotate "$REPO/site/sky.fits" --offline --votable "$OUT/m.vot" --png "$OUT/m.png" >/dev/null
SAMP_HUB="std-lockurl:file://$LOCK" "$A" samp clients --json > "$OUT/clients.json"
SAMP_HUB="std-lockurl:file://$LOCK" "$A" samp table "$OUT/m.vot" --to topcat --json > "$OUT/topcat-reply.json"
sleep 5
"$W/py/bin/python" -c "from PIL import ImageGrab; ImageGrab.grab(xdisplay=':77').save('$OUT/topcat-after-samp.png')"
cat "$OUT/topcat-reply.json"
