#!/usr/bin/env bash
# Reproduces the readers study (docs/readers.md) from nothing but the network and this repository.
# Nothing is installed in the system: everything lives under $WORK and can be deleted with `rm -rf $WORK`.
# Needs: bash, curl, tar, gcc, make, cargo (Rust), uv (or python3 -m venv), dpkg and apt-get download (Debian) for Gnuastro.
# Do not run it while something else heavy runs on the machine: the speed numbers depend on it. Never drops the OS cache.
set -euo pipefail
WORK=${WORK:-$HOME/.cache/readers-study}
REPO=${REPO:-$(cd "$(dirname "$0")/../.." && pwd)}
S=$REPO/scripts/readers
mkdir -p "$WORK"/{dl,build,bin,data,out,results}
cd "$WORK"

# 1. Reference CFITSIO 4.6.2, built -O3 (static), with fpack/funpack to write the compressed test files
[ -f dl/cfitsio-4.6.2.tar.gz ] || curl -sSLo dl/cfitsio-4.6.2.tar.gz https://heasarc.gsfc.nasa.gov/FTP/software/fitsio/c/cfitsio-4.6.2.tar.gz
echo "66fd078cc0bea896b0d44b120d46d6805421a5361d3a5ad84d9f397b1b5de2cb  dl/cfitsio-4.6.2.tar.gz" | sha256sum -c -
tar xzf dl/cfitsio-4.6.2.tar.gz -C build
(cd build/cfitsio-4.6.2 && ./configure --prefix="$WORK/cfitsio" CFLAGS="-O3" --disable-curl >/dev/null && make -j4 >/dev/null && make install >/dev/null && make fpack funpack fitsverify >/dev/null 2>&1 || true
 cp .libs/fpack .libs/funpack "$WORK/cfitsio/bin/"; cp .libs/fitsverify "$WORK/cfitsio/bin/" 2>/dev/null || cp fitsverify "$WORK/cfitsio/bin/")

# 2. Python environment (pinned to what was measured)
uv venv venv -q
UV_CACHE_DIR="$WORK/uvcache" uv pip install -q --python venv/bin/python numpy==2.5.5 astropy==8.0.3 fitsio==1.4.2

# 3. Gnuastro 0.23 from Debian 13 (only extracted, never installed), and its headers for the C runner
mkdir -p dl/gnuastro gdev && (cd dl/gnuastro && apt-get download gnuastro libgnuastro21 libcfitsio10t64 libwcs8 libgsl28 libgslcblas0 libgit2-1.9 libcurl4t64 libdeflate0 libjbig0 libjpeg62-turbo liblerc4 libtiff6 libwebp7 libsharpyuv0 libzstd1 libhttp-parser2.9 libmbedcrypto16 libmbedtls21 libmbedx509-7 libpcre2-8-0 libssh2-1t64 >/dev/null)
mkdir -p gnuastro-root && for d in dl/gnuastro/*.deb; do dpkg -x "$d" gnuastro-root; done
(cd dl/gnuastro && apt-get download libgnuastro-dev wcslib-dev >/dev/null) && for d in dl/gnuastro/libgnuastro-dev*.deb dl/gnuastro/wcslib-dev*.deb; do dpkg -x "$d" gdev; done

# 4. JDK 21 (Temurin), nom.tam.fits 1.23.1 and its three jars, Go 1.25.5
mkdir -p jdk go
curl -sSLo dl/jdk.tgz "https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jdk_x64_linux_hotspot_21.0.13.1_2.tar.gz" && tar xzf dl/jdk.tgz -C jdk --strip-components=1
curl -sSLo dl/go.tgz https://go.dev/dl/go1.25.5.linux-amd64.tar.gz && tar xzf dl/go.tgz -C go --strip-components=1
M=https://repo1.maven.org/maven2
curl -sSLo dl/nomtam.jar $M/gov/nasa/gsfc/heasarc/nom-tam-fits/1.23.1/nom-tam-fits-1.23.1.jar
curl -sSLO --output-dir dl $M/org/apache/commons/commons-compress/1.28.0/commons-compress-1.28.0.jar
curl -sSLO --output-dir dl $M/commons-io/commons-io/2.20.0/commons-io-2.20.0.jar
curl -sSLO --output-dir dl $M/org/apache/commons/commons-lang3/3.19.0/commons-lang3-3.19.0.jar

# 5. Build the runners (and Astrocrab at the revision under study). No build runs during a measurement.
CP=dl/nomtam.jar:dl/commons-compress-1.28.0.jar:dl/commons-io-2.20.0.jar:dl/commons-lang3-3.19.0.jar
GR=$WORK/gnuastro-root/usr/lib/x86_64-linux-gnu
gcc -O3 -DNDEBUG -Icfitsio/include "$S/c/cfitsio_runner.c" cfitsio/lib/libcfitsio.a -lz -lm -lpthread -o bin/cfitsio_runner
cp bin/cfitsio_runner bin/cfitsio_runner_new
gcc -O3 -DNDEBUG -DENGINE='"cfitsio-debian"' -Icfitsio/include "$S/c/cfitsio_runner.c" "$GR/libcfitsio.so.10" -lm -Wl,-rpath,"$GR" -o bin/cfitsio_debian_runner
gcc -O3 -Igdev/usr/include -Igdev/usr/include/x86_64-linux-gnu -Icfitsio/include "$S/c/gnuastro_runner.c" "$GR/libgnuastro.so.21" -Wl,-rpath,"$GR" -lm -o bin/gnuastro_runner
mkdir -p bin/java2 && jdk/bin/javac -cp $CP -d bin/java2 "$S"/java/*.java
(cd "$S/go" && GOPATH="$WORK/gopath" GOCACHE="$WORK/gocache" GOFLAGS=-mod=mod PATH="$WORK/go/bin:$PATH" go build -o "$WORK/bin/gorunner" .)
(cd "$S/rust" && CARGO_HOME="$WORK/cargo-home" CARGO_TARGET_DIR="$WORK/target-harness" cargo build --release && cp "$WORK/target-harness/release/readers-harness" "$WORK/bin/" && cp "$WORK/target-harness/release/readers-harness" "$WORK/bin/readers-harness.new")
(cd "$REPO" && CARGO_TARGET_DIR="$WORK/target" cargo build --release)

# 6. Data: generated files (deterministic) + real files. REAL_WISE and NASA_DIR are copies you provide (read-only use):
#    the eleven NASA samples from https://fits.gsfc.nasa.gov/fits_samples.html and two WISE files (see docs/readers.md).
export LD_LIBRARY_PATH=$WORK/cfitsio/lib
EXTRA=()
[ -n "${NASA_DIR:-}" ] && EXTRA+=(--nasa "$NASA_DIR")
[ -n "${WISE_INT:-}" ] && EXTRA+=(--real "$WISE_INT=r_wise_int1b.fits" ${WISE_DIFF:+"$WISE_DIFF=r_wise_difference.fits"})
venv/bin/python -I "$S/gen_data.py" data --fpack cfitsio/bin/fpack --funpack cfitsio/bin/funpack "${EXTRA[@]}"

# 7. The study. Pause anything heavy first; every command can be repeated alone.
P="venv/bin/python -I $S/study.py --work $WORK"
$P env
$P verify --out verify.csv                                   # pixel-by-pixel against the independent truth
$P speed --rounds 4 --reps 8 --warmup 2 --verify-csv verify.csv --groups speed real --out speed
$P memory --groups speed real --ids s_i16_plain.fits s_f32_plain.fits s_i16_rice_rows.fits.fz s_f32_rice_q4.fits.fz s_i16_plain.fits.gz r_wise_int1b.fits --out memory.csv
$P process --groups speed --ids s_i16_plain.fits s_i16_rice_rows.fits.fz s_f32_plain.fits s_i16_small256.fits --rounds 15 --out process.csv
$P cli --groups speed --ids s_i16_plain.fits s_i16_rice_rows.fits.fz s_f32_plain.fits s_i16_small256.fits --threads 1 --out cli.csv
# One CPU (taskset), one thread, all file types; then the thread probe and the three regimes for the plain 16-bit file
"$S/run_single_core.sh" "$WORK"
$WORK/venv/bin/python -I "$S/threads_study.py" "$WORK" probe --java --out probe_i16.csv
$WORK/venv/bin/python -I "$S/threads_study.py" "$WORK" speed --out speed_i16.csv
$WORK/venv/bin/python -I "$S/threads_study.py" "$WORK" memory --out memory_i16.csv
venv/bin/python -I "$S/checksum_study.py" "$WORK"
venv/bin/python -I "$S/date_study.py" "$WORK"
venv/bin/python -I "$S/report.py" results > results/tables.md
echo "done: $WORK/results"
