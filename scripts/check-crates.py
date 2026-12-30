"""Package the workspace and install the two CLI variants from the archives, offline."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]


def cargo(directory, command, *args):
    subprocess.run(["cargo", command, "--offline", "--locked", *args], cwd=directory, check=True)


def unpack(target, work, source):
    package = tomllib.loads((source / "Cargo.toml").read_text())["package"]
    name = f"{package['name']}-{package['version']}"
    archive = target / "package" / f"{name}.crate"
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    print(f"{digest}  {archive.name}", flush=True)
    with tarfile.open(archive, "r:gz") as crate:
        crate.extractall(work, filter="data")
    folder = work / name
    for member in ("LICENSE", "README.md", "Cargo.toml"):
        packed = "Cargo.toml.orig" if member == "Cargo.toml" else member
        if (folder / packed).read_bytes() != (source / member).read_bytes():
            raise ValueError(f"{archive.name} has an unexpected {member}")
    return folder, digest


def patch_reader(cli, reader, digest):
    """Adapt only the scratch lock entry for the registry-to-path substitution."""
    dep = tomllib.loads((cli / "Cargo.toml").read_text())["dependencies"]["crabfits"]
    if "path" in dep or not dep.get("version"):
        raise ValueError("the packaged dependency must have a version and no local path")
    lock = cli / "Cargo.lock"
    text = lock.read_text()
    entry, = [pkg for pkg in tomllib.loads(text)["package"] if pkg["name"] == "crabfits"]
    if entry["checksum"] != digest or reader.name != f"crabfits-{entry['version']}":
        raise ValueError("the CLI lock does not select the packaged reader")
    registry = f'source = "{entry["source"]}"\nchecksum = "{digest}"\n'
    if text.count(registry) != 1:
        raise ValueError("cannot identify the reader's registry fields")
    lock.write_text(text.replace(registry, ""))
    return f"patch.crates-io.crabfits.path={json.dumps(str(reader), ensure_ascii=False)}"


def install(cli, patch, prefix, desktop):
    features = ["--features", "desktop"] if desktop else []
    cargo(cli, "install", "--debug", "--path", cli, "--root", prefix, "--config", patch, *features)
    binary = prefix / "bin" / ("astrocrab.exe" if os.name == "nt" else "astrocrab")
    env = {**os.environ, "ASTROCRAB_DATA": str(prefix / "data"), "CI": "1"}

    def run(*args):
        return subprocess.check_output([binary, *args], cwd=prefix, env=env, text=True, timeout=120)

    if run("--version").strip() != cli.name.replace("-", " ", 1):
        raise ValueError(f"wrong installed version in {prefix}")
    if ("native window (this build)" in run("view", "--help")) != desktop:
        raise ValueError(f"wrong viewer in {prefix}")
    page = prefix / "sky.html"
    run("view", ROOT / "site/sky.fits", "--offline", "--no-open", "-o", page)
    if "<html" not in page.read_text():
        raise ValueError(f"missing HTML from {binary}")


def main():
    packages = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve() / "package"
    packages.mkdir(parents=True, exist_ok=True)
    os.environ["CARGO_NET_OFFLINE"] = "true"
    # Cargo installs and workspace tests otherwise share target/debug/astrocrab.
    # An install can replace that path while an integration test is running.
    with tempfile.TemporaryDirectory(dir=packages, prefix="check-crates-") as tmp:
        work = Path(tmp)
        target = work / "build"
        os.environ["CARGO_TARGET_DIR"] = str(target)
        cargo(ROOT, "package", "--workspace", "--all-features")
        reader, digest = unpack(target, work, ROOT / "crabfits")
        cli, _ = unpack(target, work, ROOT)
        for member in ("assets/fonts/LICENSE-DejaVu.txt", "assets/fonts/LICENSE-epaint.txt", "CITATION.cff"):
            if (cli / member).read_bytes() != (ROOT / member).read_bytes():
                raise ValueError(f"unexpected {member}")
        patch = patch_reader(cli, reader, digest)
        cargo(reader, "test")
        cargo(reader, "test", "--no-default-features")
        install(cli, patch, work / "server", False)
        install(cli, patch, work / "desktop", True)
        for folder in (reader, cli):
            archive = target / "package" / f"{folder.name}.crate"
            archive.replace(packages / archive.name)
    print("Both local installs passed.")


if __name__ == "__main__":
    main()
