"""Controlled replica of the full-image read under three CPU regimes, plus a measurement of the threads that work.

    python -I threads_study.py WORK probe  [--cases ID ...]            threads: created / working, per reader and regime
    python -I threads_study.py WORK speed  [--cases ID ...] [--rounds 4] [--reps 8] [--warmup 2]
    python -I threads_study.py WORK memory [--cases ID ...] [--repeat 5]

Regimes (the affinity is set once with `taskset` on the process, so every worker, pool and child inherits it):
  one     one logical CPU for every reader. Every parallelism variable is 1. crabfits and fits-well also with their
          one-thread API; their "default" configuration is run too, to show that they see one CPU.
  four    four logical CPUs on four DIFFERENT physical cores (one SMT sibling each). Parallelism variables are 4;
          crabfits API 4 threads. Libraries without a parallel mode keep their natural API and the same CPU quota.
  normal  no affinity, no environment variable, no thread argument: what a user gets by just calling the library.

Nothing parallel is invented around a serial library. What each reader really does is measured by `probe`
(see probe_one): a loop of the same read in an independent process, sampled in /proc.
"""
import argparse
import csv
import json
import os
import random
import statistics
import subprocess
import sys
import time

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import fitsref as F  # noqa: E402
import study as S  # noqa: E402

ORIGINAL_AFFINITY = os.sched_getaffinity(0)  # the readers get this one back (the monitor pins only itself)
TOPOLOGY = "/sys/devices/system/cpu/cpu%d/topology/thread_siblings_list"


def cores():
    """Logical CPUs grouped by physical core: [[0, 1], [2, 3], ...]."""
    seen, out = set(), []
    for c in sorted(int(d[3:]) for d in os.listdir("/sys/devices/system/cpu") if d.startswith("cpu") and d[3:].isdigit()):
        s = open(TOPOLOGY % c).read().strip()
        if s not in seen:
            seen.add(s)
            out.append([int(x) for part in s.split(",") for x in (range(int(part.split("-")[0]), int(part.split("-")[1]) + 1) if "-" in part else [int(part)])])
    return out


def regimes():
    c = cores()
    # the last physical cores: the first ones are the busiest for the rest of the machine's jobs (and for me, the monitor)
    return {"one": dict(cpus=[c[-4][0]], par="1"), "four": dict(cpus=[x[0] for x in c[-4:]], par="4"), "normal": dict(cpus=None, par=None)}


PAR_VARS = ["OMP_NUM_THREADS", "OPENBLAS_NUM_THREADS", "MKL_NUM_THREADS", "RAYON_NUM_THREADS", "GOMAXPROCS", "NUMEXPR_NUM_THREADS"]


def configs(w, regime):
    """label -> dict(cmd, env, arg_threads). `E` has the registry with its (one-thread) defaults; the regime overrides."""
    E = S.engines(w)
    r = regimes()[regime]
    out = {}
    for name, e in E.items():
        if name in ("crabfits-1t", "crabfits-4t", "crabfits-all", "fits-well-1t", "fits-well-all"):
            continue
        env = {k: v for k, v in e["env"].items() if k not in PAR_VARS}
        if r["par"]:
            env.update({k: r["par"] for k in PAR_VARS})
        cmd = list(e["cmd"])
        if regime == "normal" and "-XX:+UseSerialGC" in cmd:
            cmd.remove("-XX:+UseSerialGC")  # normal use: the JVM's own choice
        out[name] = dict(cmd=cmd, env=env, arg_threads=e["arg_threads"], family=e["family"])
    rust = e = E["crabfits-1t"]["cmd"]
    base = {k: v for k, v in E["crabfits-1t"]["env"].items() if k not in PAR_VARS}
    env = dict(base)
    if r["par"]:
        env.update({k: r["par"] for k in PAR_VARS})
    out["crabfits-default"] = dict(cmd=rust, env=dict(env), arg_threads=0, family="crabfits")
    out["crabfits-api-1t"] = dict(cmd=rust, env=dict(env), arg_threads=1, family="crabfits")
    if regime == "four":
        out["crabfits-api-4t"] = dict(cmd=rust, env=dict(env), arg_threads=4, family="crabfits")
    fw = E["fits-well-1t"]["cmd"]
    out["fits-well-default"] = dict(cmd=fw, env=dict(env), arg_threads=0, family="fits-well")
    one = dict(env, RAYON_NUM_THREADS="1")
    out["fits-well-rayon-1"] = dict(cmd=fw, env=one, arg_threads=1, family="fits-well")
    # the registry names that stood for these (crabfits-1t, ...) are replaced by the explicit ones above
    if os.environ.get("READERS_AB") == "1":
        # A/B of the lifetime of the previous result: every reader with a loop that can drop it gets a "+drop" twin
        # (READERS_DROP=1); the twins run interleaved with the originals in the same rounds.
        for k in list(out):
            c0 = out[k]["cmd"][0]
            if c0.endswith("readers-harness") or c0.endswith("cfitsio_runner") or "py_runner.py" in " ".join(out[k]["cmd"]):
                out[k + "+drop"] = dict(out[k], env=dict(out[k]["env"], READERS_DROP="1"))
    return out


def command(w, regime, cfg, file, hdu, op, dtype, reps, warm, plane, dump=None):
    r = regimes()[regime]
    cmd = list(cfg["cmd"])
    args = [file, str(hdu), op, dtype, str(reps), str(warm)]
    pl = "-" if plane is None else str(plane)
    if cmd[0].endswith("readers-harness"):
        args = [file, str(hdu), op, dtype, str(reps), str(warm), str(cfg["arg_threads"]), pl] + ([dump] if dump else [])
    elif "py_runner.py" in " ".join(cmd):
        args += [str(cfg["arg_threads"]), pl] + ([dump] if dump else [])
    elif cfg["arg_threads"] is None:
        args += [pl] + ([dump] if dump else [])
    else:
        args += [str(cfg["arg_threads"]), pl] + ([dump] if dump else [])
    full = cmd + args
    if r["cpus"]:
        full = ["taskset", "-c", ",".join(map(str, r["cpus"]))] + full
    env = dict(os.environ)
    for k in PAR_VARS:
        env.pop(k, None)
    env.update(cfg["env"])
    return full, env


def json_line(text):
    lines = [x for x in text.strip().splitlines() if x.startswith("{")]
    return json.loads(lines[-1]) if lines else None


# ------------------------------------------------------------------------------------------------ probe
def task_state(pid):
    """tid -> (comm, state, cpu_ns, last_cpu) for every thread of the process (best effort: threads may vanish)."""
    out = {}
    try:
        tids = os.listdir("/proc/%d/task" % pid)
    except OSError:
        return out
    for t in tids:
        try:
            st = open("/proc/%d/task/%s/stat" % (pid, t)).read()
            ss = open("/proc/%d/task/%s/schedstat" % (pid, t)).read().split()
        except OSError:
            continue
        i, j = st.rfind(")"), st.find("(")
        f = st[i + 2:].split()
        out[int(t)] = (st[j + 1:i], f[0], int(ss[0]), int(f[36]))
    return out


def probe_one(w, regime, label, cfg, case, window=(3.0, 6.0)):
    """Run the same read in a loop in its own process and sample it every ~1 ms during a steady window (imports, JIT
    and warmup are before it). Reports threads CREATED (distinct TIDs seen), threads that EXECUTED (>= 2 ms of CPU in
    the window), how many were running at once, CPU seconds per wall second, and the CPUs they used. A thread that is
    only created and idle is not counted as working. Short-lived threads can be missed by a 1 ms sampler: the
    cpu_over_wall column (from the kernel's own process accounting, which includes exited threads) is the control."""
    full, env = command(w, regime, cfg, S.fpath(w, case), case["hdu"], "full", "f32", 100000, 3, case["plane"])
    p = subprocess.Popen(full, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, preexec_fn=lambda: os.sched_setaffinity(0, ORIGINAL_AFFINITY))
    t0 = time.perf_counter()
    first, seen, comm, cpu_at, usedcpu, runs, ntask = {}, {}, {}, {}, set(), [], []
    w0 = w1 = None
    try:
        while True:
            now = time.perf_counter() - t0
            if now > window[1] or p.poll() is not None:
                break
            ts = task_state(p.pid)
            if not ts:
                time.sleep(0.001)
                continue
            if now >= window[0]:
                if w0 is None:
                    w0 = (now, proc_cpu(p.pid))
                    first = {t: v[2] for t, v in ts.items()}
                for t, (cm, stt, ns, cpu) in ts.items():
                    seen.setdefault(t, ns)
                    first.setdefault(t, 0)
                    cpu_at[t] = ns
                    comm[t] = cm
                    if stt == "R":
                        usedcpu.add(cpu)
                runs.append(sum(1 for v in ts.values() if v[1] == "R"))
                ntask.append(len(ts))
                w1 = (now, proc_cpu(p.pid))
            time.sleep(0.0007)
    finally:
        affinity = None
        try:
            affinity = sorted(os.sched_getaffinity(p.pid))
        except OSError:
            pass
        p.kill()
        p.wait()
    if w0 is None or w1 is None or w1[0] - w0[0] < 1:
        return dict(regime=regime, config=label, status="no steady window (process ended early)")
    work = {t: (cpu_at[t] - first.get(t, 0)) / 1e6 for t in cpu_at}
    workers = {t: ms for t, ms in work.items() if ms >= 2.0}
    by = {}
    for t, ms in workers.items():
        by.setdefault(comm[t], []).append(ms)
    return dict(regime=regime, config=label, status="ok", cpus_allowed=",".join(map(str, affinity or [])), n_allowed=len(affinity or []),
                threads_seen_distinct=len(cpu_at), max_tasks_at_once=max(ntask), threads_with_cpu_work=len(workers),
                max_running_at_once=max(runs), mean_running=round(statistics.mean(runs), 2),
                cpu_over_wall=round((w1[1] - w0[1]) / (w1[0] - w0[0]), 2), distinct_cpus_running_on=len(usedcpu),
                comm_workers="; ".join("%s x%d" % (k, len(v)) for k, v in sorted(by.items())),
                window_s=round(w1[0] - w0[0], 1))


def proc_cpu(pid):
    try:
        st = open("/proc/%d/stat" % pid).read()
    except OSError:
        return 0.0
    f = st[st.rfind(")") + 2:].split()
    return (int(f[11]) + int(f[12])) / os.sysconf("SC_CLK_TCK")


def cmd_probe(a):
    w = a.work
    os.sched_setaffinity(0, {0, 1})  # the sampler stays out of the CPUs of the regimes
    cases = {c["id"]: c for c in S.manifest(w)}
    rows = []
    for cid in a.cases:
        for regime in a.regimes:
            for label, cfg in configs(w, regime).items():
                if a.only and label not in a.only:
                    continue
                if os.path.basename(cfg["cmd"][0]) == "java" and not a.java:
                    continue
                r = probe_one(w, regime, label, cfg, cases[cid])
                r["case"] = cid
                r["load1"] = os.getloadavg()[0]
                rows.append(r)
                print(json.dumps(r), flush=True)
    S.write_csv(os.path.join(w, "results", a.out), rows, ["case", "regime", "config", "status", "cpus_allowed", "n_allowed", "threads_seen_distinct", "max_tasks_at_once",
                                                         "threads_with_cpu_work", "max_running_at_once", "mean_running", "cpu_over_wall", "distinct_cpus_running_on", "comm_workers", "window_s", "load1"])


# ------------------------------------------------------------------------------------------------ speed, validity, memory
def check_exact(w, regime, label, cfg, case, T, op="full"):
    dump = os.path.join(w, "out", "dump_t.bin")
    if os.path.exists(dump):
        os.remove(dump)
    full, env = command(w, regime, cfg, S.fpath(w, case), case["hdu"], op, "f32", 1, 0, case["plane"], dump)
    p = subprocess.run(full, env=env, capture_output=True, text=True)
    r = json_line(p.stdout) or {}
    if r.get("status") != "ok" or not os.path.exists(dump):
        return r.get("status", "error"), r.get("msg", "")
    out = np.fromfile(dump, dtype=np.float32)
    os.remove(dump)
    t = T.of(case)
    return S.compare(out, F.to_f32(S.crop_of(t) if op == "center" else t))["cls"], ""


def cmd_speed(a):
    w = a.work
    cases = {c["id"]: c for c in S.manifest(w)}
    T = S.Truth(w)
    rows, samples = [], []
    for cid in a.cases:
        case = cases[cid]
        for regime in a.regimes:
            cf = {k: v for k, v in configs(w, regime).items() if not a.only or k in a.only}
            valid = {}
            for k, cfg in cf.items():
                valid[k] = check_exact(w, regime, k, cfg, case, T, a.op)
            ok = [k for k, v in valid.items() if v[0] in ("exact", "within 1 ulp", "close (error <= 2^-22 of the largest value)")]
            times = {k: [] for k in ok}
            random.seed(a.seed)
            for rd in range(a.rounds):
                order = ok[:]
                random.shuffle(order)
                for k in order:
                    full, env = command(w, regime, cf[k], S.fpath(w, case), case["hdu"], a.op, "f32", a.reps, a.warmup, case["plane"])
                    p = subprocess.run(full, env=env, capture_output=True, text=True)
                    r = json_line(p.stdout)
                    if r and r.get("status") == "ok":
                        times[k] += [t / 1e6 for t in r["times_ns"]]
                        for t in r["times_ns"]:
                            samples.append(dict(case=cid, op=a.op, regime=regime, config=k, round=rd, ms=t / 1e6))
            load = os.getloadavg()[0]
            for k in cf:
                row = dict(case=cid, op=a.op, regime=regime, config=k, validated=valid[k][0], note=valid[k][1][:120], load1=round(load, 2))
                t = sorted(times.get(k, []))
                if t:
                    med = statistics.median(t)
                    row.update(n=len(t), median_ms=round(med, 2), p95_ms=round(t[min(len(t) - 1, int(0.95 * len(t)))], 2), min_ms=round(t[0], 2),
                               mad_ms=round(statistics.median([abs(x - med) for x in t]), 2))
                rows.append(row)
                print(json.dumps(row), flush=True)
    S.write_csv(os.path.join(w, "results", a.out), rows, ["case", "op", "regime", "config", "validated", "n", "median_ms", "p95_ms", "min_ms", "mad_ms", "load1", "note"])
    S.write_csv(os.path.join(w, "results", a.out.replace(".csv", "_samples.csv")), samples)


def rss(w, regime, cfg, case, op):
    full, env = command(w, regime, cfg, S.fpath(w, case), case["hdu"], op, "f32", 1, 0, case["plane"])
    p = subprocess.run([os.path.join(w, "bin", "rsswrap")] + full, env=env, capture_output=True, text=True)
    for line in p.stderr.splitlines():
        if line.startswith("@@RSS"):
            f = line.split()
            return int(f[1]) / 1024.0, float(f[2]) + float(f[3])
    return None, None


def cmd_memory(a):
    w = a.work
    cases = {c["id"]: c for c in S.manifest(w)}
    rows = []
    for cid in a.cases:
        for regime in a.regimes:
            for k, cfg in configs(w, regime).items():
                if a.only and k not in a.only:
                    continue
                base = [rss(w, regime, cfg, cases[cid], "header") for _ in range(a.repeat)]
                peak = [rss(w, regime, cfg, cases[cid], "full") for _ in range(a.repeat)]
                if not all(x[0] for x in base + peak):
                    continue
                row = dict(case=cid, op=a.op, regime=regime, config=k, base_mib=round(statistics.median(x[0] for x in base), 1),
                           peak_mib=round(statistics.median(x[0] for x in peak), 1), cpu_s=round(statistics.median(x[1] for x in peak), 3))
                row["extra_mib"] = round(row["peak_mib"] - row["base_mib"], 1)
                rows.append(row)
                print(json.dumps(row), flush=True)
    S.write_csv(os.path.join(w, "results", a.out), rows)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("work")
    sub = ap.add_subparsers(dest="cmd", required=True)
    for n, f in (("probe", cmd_probe), ("speed", cmd_speed), ("memory", cmd_memory)):
        p = sub.add_parser(n)
        p.add_argument("--cases", nargs="+", default=["s_i16_plain.fits"])
        p.add_argument("--regimes", nargs="+", default=["one", "four", "normal"])
        p.add_argument("--only", nargs="*")
        p.add_argument("--out", default="%s_threads.csv" % n)
        p.add_argument("--rounds", type=int, default=4)
        p.add_argument("--reps", type=int, default=8)
        p.add_argument("--warmup", type=int, default=2)
        p.add_argument("--repeat", type=int, default=5)
        p.add_argument("--op", default="full", choices=["full", "center"])
        p.add_argument("--seed", type=int, default=7)
        p.add_argument("--java", action="store_true", help="include nom.tam in the probe")
        p.set_defaults(f=f)
    a = ap.parse_args()
    a.work = os.path.abspath(a.work)
    a.f(a)


if __name__ == "__main__":
    main()
