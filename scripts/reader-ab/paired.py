"""Build the v0.6.3 and working readers into the same executable for a layout control.

Usage: python3 -I paired.py NEW_BIN_DIR
Run build.sh first to have the locked dependencies in Cargo's offline cache.
Then run matrix.py with NEW_BIN_DIR/reader-ab-ref and NEW_BIN_DIR/reader-ab-cand.
The two names are hard links. Each invocation still runs in a separate process.
"""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib

source = Path(__file__).resolve().parent
repo = source.parents[1]


def replace_once(text, old, new):
    if text.count(old) != 1:
        raise ValueError(f"Expected exactly one occurrence of {old!r}")
    return text.replace(old, new)


def revision(path):
    return subprocess.check_output(["git", "show", f"v0.6.3:{path}"], cwd=repo).decode()


def packages(lock):
    return {(p["name"], p["version"], p.get("checksum")) for p in tomllib.loads(lock)["package"]}


def build(stage):
    # Rename only the old package, without editing its reader code. Shared
    # dependencies have one layout. Distinct decoders keep their own code.
    ref = stage / "reference"
    ref.mkdir()
    with subprocess.Popen(
        ["git", "archive", "v0.6.3:crabfits", "src", "README.md"], cwd=repo, stdout=subprocess.PIPE
    ) as archive:
        subprocess.run(["tar", "-xf", "-", "-C", ref], stdin=archive.stdout, check=True)
    if archive.returncode:
        raise RuntimeError("archive failed")
    ref_cargo = replace_once(revision("crabfits/Cargo.toml"), 'name = "crabfits"', 'name = "crabfits-ref"')
    (ref / "Cargo.toml").write_text(ref_cargo)
    current = stage / "crabfits"
    current.mkdir()
    for name in ("Cargo.toml", "README.md"):
        shutil.copyfile(repo / "crabfits" / name, current / name)
    shutil.copytree(repo / "crabfits" / "src", current / "src")
    bench = stage / "scripts" / "reader-ab"
    (bench / "src").mkdir(parents=True)
    cargo = replace_once(
        (source / "Cargo.toml").read_text(),
        "[dependencies]",
        '[dependencies]\ncrabfits-ref = { path = "../../reference" }',
    )
    (bench / "Cargo.toml").write_text(cargo)
    pinned = (source / "Cargo.lock").read_text()
    lock = bench / "Cargo.lock"
    old = revision("scripts/reader-ab/Cargo.lock")
    # Include the released decoder's original versions even if they are no
    # longer normal dependencies of the candidate. Keep both sets pinned.
    extra = [b for b in old.split("[[package]]")[1:] if "checksum =" in b and b.strip() not in pinned]
    lock.write_text(pinned.rstrip() + "".join("\n\n[[package]]" + b.rstrip() for b in extra) + "\n")
    # Instantiate the same measurement function for each library. Choose the
    # function by executable name once, before the clock or any read.
    text = (source / "src" / "main.rs").read_text()
    once = text[text.index("fn once(") : text.index("fn main()")]
    both = "mod published {\nuse crabfits_ref as crabfits;\npub(super) " + once + "}\n"
    text = replace_once(text, "fn main() {", both + "fn main() {")
    text = replace_once(
        text,
        "    let mut keep = Vec::new();",
        """
    let once = match std::path::Path::new(&a[0]).file_name().and_then(|s|s.to_str()) {
        Some("reader-ab-ref") => published::once,
        Some("reader-ab-cand") => once,
        _ => panic!("invoke as reader-ab-ref or reader-ab-cand"),
    };
    let mut keep = Vec::new();""",
    )
    (bench / "src" / "main.rs").write_text(text)
    env = dict(os.environ, CARGO_TARGET_DIR=str(stage / "target"))
    subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--offline"],
        cwd=bench,
        env=env,
        stdout=subprocess.DEVNULL,
        check=True,
    )
    if packages(lock.read_text()) != packages(pinned) | packages(old) | {("crabfits-ref", "0.1.0", None)}:
        raise RuntimeError("unexpected dependencies")
    subprocess.run(["cargo", "build", "--offline", "--locked", "--release"], cwd=bench, env=env, check=True)
    return stage / "target" / "release" / "reader-ab"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    dest = parser.parse_args().destination.resolve()
    dest.mkdir(parents=True)
    with tempfile.TemporaryDirectory(dir=dest) as folder:
        result = build(Path(folder))
        (dest / "reader-ab-ref").hardlink_to(result)
        (dest / "reader-ab-cand").hardlink_to(result)
