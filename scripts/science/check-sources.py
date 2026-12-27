"""Verify the frozen sources without changing a checked-out file."""

import hashlib
import os
import shutil
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[2]
DATA = ROOT / "docs/science-data"
FROZEN = "25df704017693fd588cbbd34a2aaa499a756fbbbb58f6981aaa380a3982b0075"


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
    verify(DATA / "frozen.sha256", FROZEN)
    frozen = manifest("frozen")
    edited = manifest("release")
    if len(frozen) != 146 or not edited.keys() <= frozen.keys():
        raise ValueError("unexpected source inventory")
    for name, digest in frozen.items():
        verify(ROOT / name, edited.get(name, digest))
    # Work in a new directory. Neither the work tree nor the index is patched.
    base = Path(os.environ.get("TMPDIR", str(Path.home() / ".cache")))
    base.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=base) as tmp:
        for name in edited:
            dest = Path(tmp) / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / name, dest)
        env = dict(os.environ, GIT_CEILING_DIRECTORIES=str(Path(tmp).resolve().parent))
        subprocess.run(
            ["git", "apply", "--no-index", "--reverse", DATA / "after-validation.patch"],
            cwd=tmp,
            env=env,
            check=True,
        )
        for name in edited:
            verify(Path(tmp) / name, frozen[name])
    print(f"Verified {len(frozen)} original files and {len(edited)} recorded release edits.")


if __name__ == "__main__":
    main()
