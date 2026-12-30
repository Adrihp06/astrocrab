## Choose a build

The fastest route is a [prebuilt archive](../index.html#start). No compiler or Python is needed. There are seven archives for tag `v0.7.12`.
They hold the executable, README and licence in a named directory.

| Archive | Window of `astrocrab view` | For |
|---|---|---|
| `astrocrab-x86_64-unknown-linux-gnu.tar.gz`, `astrocrab-aarch64-unknown-linux-gnu.tar.gz` | yes | Linux desktop, built on Ubuntu 22.04 (glibc 2.35 or newer) |
| `astrocrab-x86_64-apple-darwin.tar.gz`, `astrocrab-aarch64-apple-darwin.tar.gz` | yes | macOS Intel and Apple silicon |
| `astrocrab-x86_64-pc-windows-msvc.zip` | yes | Windows x86_64 |
| `astrocrab-x86_64-unknown-linux-musl.tar.gz`, `astrocrab-aarch64-unknown-linux-musl.tar.gz` | no | Terminals and servers, static, and the HTML page of `view` |

These executables are unsigned. Check the SHA256 sum before opening them. macOS Gatekeeper and Windows SmartScreen may ask for confirmation on first use.

A build without a window still has every command, and `astrocrab view` writes a local HTML page. On Linux the window loads libX11, xkbcommon and OpenGL (or EGL) when it runs, so the static musl build cannot show one. See [the desktop viewer](desktop.html).

## Linux and macOS

Use Bash in an empty download directory with curl, tar and sha256sum (Linux) or shasum (macOS). This selects the archive for the current shell
architecture, verifies it against the release manifest and installs for your user. Set `FLAVOUR=terminal` before it on Linux to take the musl
build without a window. Review any existing executable at the destination before replacing it.

```sh
(
  set -eu
  case "$(uname -s)-$(uname -m)-${FLAVOUR:-desktop}" in
    Linux-x86_64-desktop) target=x86_64-unknown-linux-gnu ;;
    Linux-aarch64-desktop) target=aarch64-unknown-linux-gnu ;;
    Linux-x86_64-terminal) target=x86_64-unknown-linux-musl ;;
    Linux-aarch64-terminal) target=aarch64-unknown-linux-musl ;;
    Darwin-x86_64-*) target=x86_64-apple-darwin ;;
    Darwin-arm64-*) target=aarch64-apple-darwin ;;
    *) echo "No archive for this platform" >&2; exit 1 ;;
  esac
  base=https://github.com/Adrihp06/astrocrab/releases/download/v0.7.12
  file=astrocrab-$target.tar.gz
  curl -fLO "$base/$file"
  curl -fLO "$base/SHA256SUMS"
  grep -F "  $file" SHA256SUMS > selected.sha256
  case "$(uname -s)" in
    Linux) sha256sum -c selected.sha256 ;;
    Darwin) shasum -a 256 -c selected.sha256 ;;
  esac
  tar -xzf "$file"
  mkdir -p "$HOME/.local/bin"
  install -m 755 "astrocrab-$target/astrocrab" "$HOME/.local/bin/astrocrab"
)
```

Add the export line to your shell startup file for future terminals.

```sh
export PATH="$HOME/.local/bin:$PATH"
command -v astrocrab
astrocrab --version
```

## Windows x86_64

Use PowerShell in a new directory. This keeps the program in the extracted folder. Add that folder to your user Path in Environment Variables for future terminals.

```powershell
$ErrorActionPreference = 'Stop'
$base = 'https://github.com/Adrihp06/astrocrab/releases/download/v0.7.12'
$folder = 'astrocrab-x86_64-pc-windows-msvc'
$file = "$folder.zip"
Invoke-WebRequest "$base/$file" -OutFile $file
Invoke-WebRequest "$base/SHA256SUMS" -OutFile SHA256SUMS
$hash = (Get-FileHash $file -Algorithm SHA256).Hash
if ((Get-Content SHA256SUMS) -notcontains "$hash  $file") { throw 'Checksum mismatch' }
Expand-Archive $file -DestinationPath .
$env:Path = "$PWD\$folder;$env:Path"
Get-Command astrocrab
astrocrab --version
```

## Install with Cargo

With current stable Rust and Cargo, Git, a C/C++ toolchain and a working linker, run the pinned command below. Use build-essential on Debian, Xcode Command Line Tools on macOS or MSVC Build Tools and Windows SDK on Windows. Some native dependency builds may need CMake. SQLite is bundled. The first compilation downloads dependencies and takes longer than extracting an archive.

```sh
cargo install --git https://github.com/Adrihp06/astrocrab --tag v0.7.12 --locked --features desktop astrocrab
```

That builds the desktop version, with the window of `astrocrab view`. On Debian and Ubuntu it needs `pkg-config`, `libxkbcommon-dev`, `libwayland-dev`, `libx11-dev`, `libxcursor-dev`, `libxi-dev`, `libxrandr-dev`, `libgl1-mesa-dev` and `libegl1-mesa-dev`. For terminals and servers, leave the feature out. Do not mix the two commands.

```sh
cargo install --git https://github.com/Adrihp06/astrocrab --tag v0.7.12 --locked astrocrab
```

Cargo normally puts the binary in `~/.cargo/bin`. No package named astrocrab was available from the crates.io sparse index, npm or PyPI in the 25 December 2026 check. Use the linked repository and verify the tag.

## Update or remove

Check the [release notes](https://github.com/Adrihp06/astrocrab/releases) for changes. Back up your data directory with all processes closed. Repeat the archive procedure in a fresh folder with the new tag and matching sums, or change the Cargo tag and add `--force` when replacing the previous install. Verify the executable path and help. `local update` refreshes catalogues only.

Remove the extracted binary or run `cargo uninstall astrocrab` for a Cargo installation. Data and source overrides are separate. See [storage and backups](operations.html#files-and-freshness).

## Build a checkout

Both builds can create a [two-night comparison page](view.html#reproduce-a-two-night-example). Select the desktop build for interactive layer loading and selection export.

Start at the root of the source tree and build without replacing your installed CLI. In a Git checkout you can confirm the revision with `git rev-parse --short HEAD`. On a Mac, install the Rust toolchain and Xcode Command Line Tools first. The initial build needs any dependencies that are missing from the Cargo cache.

```sh
cargo build --release --locked -p astrocrab                      # terminal and server
cargo build --release --locked -p astrocrab --features desktop   # with the window
./target/release/astrocrab --version
./target/release/astrocrab view site/sky.fits --window --offline
```

The last command requires the desktop build. On Windows use `.\target\release\astrocrab.exe`. See [development](engineering.html) for the test matrix.
