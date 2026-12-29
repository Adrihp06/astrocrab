"""Verify the frozen sources without changing a checked-out file."""

import argparse
import hashlib
import os
import shutil
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[2]
DATA = ROOT / "docs/science-data"
FROZEN = "25df704017693fd588cbbd34a2aaa499a756fbbbb58f6981aaa380a3982b0075"
RELEASE = "5341809ef62921f6122419c4c6e37ee68d4c5d18"


def verify(path, expected):
    if hashlib.sha256(path.read_bytes()).hexdigest() != expected:
        raise ValueError(f"{path.name} differs from its manifest")


def manifest(which):
    pairs = {}
    for line in (DATA / f"{which}.sha256").read_text().splitlines():
        digest, name = line.split("  ", 1)
        if name in pairs or not (ROOT / name).resolve(strict=True).is_relative_to(ROOT):
            raise ValueError(f"invalid manifest entry {name}")
        pairs[name] = digest
    return pairs


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--historical", action="store_true", help="Verify the exact 0.7.0 tree from local Git history")
    args = parser.parse_args()
    verify(DATA / "frozen.sha256", FROZEN)
    frozen = manifest("frozen")
    edited = manifest("release")
    if len(frozen) != 146 or not edited.keys() <= frozen.keys():
        raise ValueError("unexpected source inventory")
    # Work in a new directory. Neither the work tree nor the index is patched.
    base = Path(os.environ.get("TMPDIR", str(Path.home() / ".cache")))
    base.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=base) as tmp:
        for name, digest in frozen.items():
            path = ROOT / name
            if args.historical:
                # The experiment predates later changes. Never rewrite a
                # recorded digest to make today's checkout pass as the pilot.
                data = subprocess.check_output(["git", "show", f"{RELEASE}:{name}"], cwd=ROOT)
                path = Path(tmp) / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data)
            verify(path, edited.get(name, digest))
            if name in edited and not args.historical:
                dest = Path(tmp) / name
                dest.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(path, dest)
        env = dict(os.environ, GIT_CEILING_DIRECTORIES=str(Path(tmp).resolve().parent))
        subprocess.run(
            ["git", "apply", "--no-index", "--reverse", DATA / "after-validation.patch"],
            cwd=tmp,
            env=env,
            check=True,
        )
        for name in edited:
            verify(Path(tmp) / name, frozen[name])
    source = RELEASE if args.historical else "checkout"
    print(f"Verified {len(frozen)} original files and {len(edited)} recorded release edits from {source}.")


if __name__ == "__main__":
    main()
