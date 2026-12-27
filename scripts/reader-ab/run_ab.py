#!/usr/bin/env python3 -I
"""Interleaved A/B (ABBA / BAAB alternating) of independent processes on ONE fixed logical CPU.
usage: run_ab.py OUT.csv FILE BLOCKS PROCS_PER_VARIANT REPS [MODE] [CPU] [BIN_A BIN_B] [HDU]
Each process does REPS reads (rep 0 = first read of the process, kept, flagged cold). Nothing is discarded.
Variants are named A and B; default A=reader-ab-ref, B=reader-ab-cand in $P95/bin. A/A test: pass the same binary twice."""

import os
import subprocess
import sys

out, file, blocks, per, reps = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]), int(sys.argv[5])
mode = sys.argv[6] if len(sys.argv) > 6 else "full"
cpu = sys.argv[7] if len(sys.argv) > 7 else "12"
p95 = os.environ.get("P95", os.path.expanduser("~/.cache/astrocrab-community/p95"))
A = sys.argv[8] if len(sys.argv) > 8 else f"{p95}/bin/reader-ab-ref"
B = sys.argv[9] if len(sys.argv) > 9 else f"{p95}/bin/reader-ab-cand"
hdu = str(int(sys.argv[10])) if len(sys.argv) > 10 else "0"
if min(blocks, per, reps) < 1 or int(hdu) < 0:
    sys.exit("positive block, process and repetition counts and a non-negative HDU are required")
modeb = os.environ.get("MODE_B", mode)  # e.g. MODE=full MODE_B=into: same binary, new vector vs reused vector
env = dict(os.environ, RAYON_NUM_THREADS="1", OMP_NUM_THREADS="1")


def load():
    return os.getloadavg()[0]


with open(out, "w") as f:
    f.write("variant,block,proc,rep,wall_ns,cpu_ns,minflt,vol_ctx,invol_ctx,sumbits,load1,vmhwm_kib\n")
    for b in range(blocks):
        pat = "AB" if b % 2 == 0 else "BA"
        order = []
        for k in range(per):
            order += list(pat if k % 2 == 0 else pat[::-1])
        for p, v in enumerate(order):
            exe = A if v == "A" else B
            r = subprocess.run(
                ["taskset", "-c", cpu, exe, file, str(reps), mode if v == "A" else modeb, hdu],
                capture_output=True,
                text=True,
                env=env,
            )
            if r.returncode:
                sys.exit("failed: " + r.stderr)
            lines = r.stdout.strip().splitlines()
            hwm = next((line.split()[1] for line in lines if line.startswith("#VmHWM")), "")
            samples = [line for line in lines if not line.startswith("#")]
            if len(samples) != reps or not hwm:
                sys.exit("missing samples or peak memory")
            for line in samples:
                f.write(f"{v},{b},{p},{line},{load():.2f},{hwm}\n")
        f.flush()
