"""Call the Astrocrab CLI from Python with structured input and output and no shell.

Every call is an argument list handed to subprocess.run (shell=False), so a file name with spaces, quotes, `;` or `$`
is one argument and never code. Exit codes are told apart: 0 ok, 3 some service did not answer (the output is still
valid and is returned with `partial=True`), anything else raises AstrocrabError with the stderr of the command.

    from astrocrab import Astrocrab
    a = Astrocrab()                                  # the binary on PATH, or Astrocrab("/path/to/astrocrab")
    r = a.identify("sky.fits", pixel=(50, 35), offline=True)   # r.data is the parsed JSON report
    a.annotate_tables("sky.fits", "out/")            # VOTable, ECSV, Gnuastro text, CSV, DS9 regions

Astropy is only needed by `read_votable` / `read_ecsv` (astropy.table); the rest uses the standard library.
"""
import json
import os
import subprocess
import tempfile
from dataclasses import dataclass, field


class AstrocrabError(RuntimeError):
    def __init__(self, args, code, stderr):
        super().__init__(f"astrocrab {' '.join(map(str, args))} exited {code}: {stderr.strip()[:500]}")
        self.code, self.stderr = code, stderr


@dataclass
class Result:
    code: int
    stdout: str
    stderr: str
    data: object = None
    partial: bool = field(default=False)


class Astrocrab:
    def __init__(self, binary="astrocrab", timeout=300):
        self.binary, self.timeout = binary, timeout

    def run(self, *args, ok=(0,), partial=(3,), parse_json=False):
        args = [str(a) for a in args]
        p = subprocess.run([self.binary, *args], capture_output=True, text=True, timeout=self.timeout, shell=False)
        if p.returncode not in ok and p.returncode not in partial:
            raise AstrocrabError(args, p.returncode, p.stderr)
        r = Result(p.returncode, p.stdout, p.stderr, partial=p.returncode in partial)
        if parse_json:
            r.data = json.loads(p.stdout)
        return r

    def identify(self, image, pixel, origin=1, offline=False, replay=None, report=None, part=None):
        """`pixel` is (x, y) with the centre of the first pixel at `origin` (default 1,1, as DS9 and FITS)."""
        args = ["identify", image, "--pixel", pixel[0], pixel[1], "--origin", origin, "--json"]
        if offline:
            args.append("--offline")
        if replay:
            args += ["--replay", replay]
        if part is not None:
            args += ["--part", part]
        for r in [report] if isinstance(report, str) else (report or []):
            args += ["--report", r]
        return self.run(*args, parse_json=True)

    def annotate_tables(self, image, outdir, offline=True, **extra):
        """Writes marks.{full.csv,siril.csv,reg,vot,ecsv,txt} in `outdir`; returns their paths."""
        os.makedirs(outdir, exist_ok=True)
        paths = {k: os.path.join(outdir, v) for k, v in dict(
            csv="marks.full.csv", siril="marks.siril.csv", ds9="marks.reg", votable="marks.vot",
            ecsv="marks.ecsv", gnuastro="marks.txt").items()}
        args = ["annotate", image] + (["--offline"] if offline else [])
        for k, p in paths.items():
            args += [f"--{k}", p]
        for k, v in extra.items():
            args += [f"--{k.replace('_', '-')}", v]
        self.run(*args)
        return paths


def read_votable(path):
    from astropy.io.votable import parse
    return parse(path, verify="exception").get_first_table().to_table()


def read_ecsv(path):
    from astropy.table import Table
    return Table.read(path, format="ascii.ecsv")


def with_temp_dir(fn):
    """Run fn(dir) in a temporary directory that lives under the cache, not /tmp, and is removed afterwards."""
    base = os.path.expanduser("~/.cache/astrocrab-python")
    os.makedirs(base, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=base) as d:
        return fn(d)
