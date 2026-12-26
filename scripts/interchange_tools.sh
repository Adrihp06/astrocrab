#!/bin/sh
# Unprivileged DS9, XPA, Xvfb and xdotool for the interchange tests: the official Debian packages are downloaded with
# `apt-get download` and extracted into a folder, never installed. Nothing is written outside that folder.
#   scripts/interchange_tools.sh DIR          # DIR is outside the repository, e.g. ~/.cache/astrocrab-work/stage-6
#   . DIR/env.sh; DIR/start_x.sh              # then DISPLAY=:77, ds9, xpaget, xpaset and xdotool work
#   scripts/interchange_tools.sh DIR clean    # removes everything
# Needs Debian or Ubuntu with apt, curl and python3. Xvfb looks for xkbcomp in /usr/bin: a copy of Xvfb is patched to look
# in its working directory (the start script runs it there with a link to the xkbcomp that was extracted).
set -eu
DIR=${1:?folder}
case "$DIR" in /tmp/*|/dev/shm/*) echo "use a folder that is not RAM" >&2; exit 1;; esac
[ "${2:-}" = clean ] && { rm -rf "$DIR"; exit 0; }
mkdir -p "$DIR/debs" "$DIR/root" "$DIR/xpa"
cd "$DIR/debs"
apt-get install --print-uris -y saods9 xpa-tools xvfb xauth xdotool 2>/dev/null | grep -o "'http[^']*'" | tr -d "'" > uris.txt
xargs -n1 -P4 curl -sSLO < uris.txt
for d in *.deb; do dpkg-deb -x "$d" ../root; done
cd "$DIR"
python3 - <<'PY'
b = open('root/usr/bin/Xvfb', 'rb').read()
old = b'/usr/bin\0'
assert b.count(old) == 1
open('Xvfb-local', 'wb').write(b.replace(old, b'.\0' + b'\0' * 7))
PY
chmod +x Xvfb-local
ln -sf "$DIR/root/usr/bin/xkbcomp" xkbcomp
cat > env.sh <<ENV
R=$DIR/root
export PATH=\$R/usr/bin:\$PATH
export LD_LIBRARY_PATH=\$R/usr/lib/x86_64-linux-gnu:\$R/usr/lib:\${LD_LIBRARY_PATH:-}
export TCL_LIBRARY=\$R/usr/share/tcltk/tcl8.6
export TK_LIBRARY=\$R/usr/share/tcltk/tk8.6
export TCL8_6_TM_PATH=\$R/usr/share/tcltk/tcl8.6/tcl8
export TCLLIBPATH="\$R/usr/share/tcltk \$R/usr/lib/tcltk/x86_64-linux-gnu \$R/usr/share/tcltk/tcllib2.0 \$R/usr/share/tcltk/tklib0.9 \$R/usr/share/tcltk/tkcon2.7.10 \$R/usr/share/tcltk/awthemes \$R/usr/share/tcltk/ttkthemes"
export DS9_HOME=\$R/usr/share/saods9
export XPA_METHOD=local
export XPA_TMPDIR=$DIR/xpa
# Fonts: any fontconfig file that points to a folder with TrueType fonts (here the one the browser tests use)
export FONTCONFIG_FILE=\${FONTCONFIG_FILE:-\$HOME/.config/fontconfig/fonts.conf}
export DISPLAY=:77
ENV
cat > start_x.sh <<'SH'
#!/bin/sh
cd "$(dirname "$0")" && . ./env.sh
pgrep -f "Xvfb-local :77" >/dev/null || (./Xvfb-local :77 -screen 0 1280x900x24 -xkbdir /usr/share/X11/xkb -nolisten tcp >xvfb.log 2>&1 &)
sleep 1
SH
chmod +x start_x.sh
# The `ds9` script of Debian runs /usr/bin/wish: run the same file with the extracted wish
cat > ds9.sh <<'SH'
#!/bin/sh
. "$(dirname "$0")/env.sh"
exec wish -f "$DS9_HOME/library/ds9.tcl" "$@"
SH
chmod +x ds9.sh
echo "ready: . $DIR/env.sh; $DIR/start_x.sh; $DIR/ds9.sh -title NAME &"
