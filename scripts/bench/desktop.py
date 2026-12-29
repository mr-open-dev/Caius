#!/usr/bin/env python3
"""Starts a desktop app on a virtual screen and measures it.

For each run:
  - window shown: time from starting the app until its window is on screen (xdotool finds it)
  - settled: time until the memory of the app stops changing (about 2% over three seconds)
  - memory, settled: the app and everything it started (its windows' processes and its daemon)
      RSS: resident memory, summed. Shared libraries count once per process, so this is an upper bound.
      PSS: proportional share. Shared memory is split between the processes that use it. This is the real share.
  - memory, idle: the same ten seconds later, with nothing happening

Caveat: this does not send a message. The desktop apps are not given the same reply workload, so only
start-up and memory are compared, not reply time.

Usage: desktop.py --app PATH --title Caius --match caius-app --label "caius desktop" --out DIR [--runs 3]
"""
import argparse
import json
import os
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def processes():
    """Every process: pid -> (parent pid, program path, command line)."""
    found = {}
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            stat = (entry / "stat").read_text()
            ppid = int(stat.rsplit(")", 1)[1].split()[1])
            try:
                exe = os.readlink(entry / "exe")
            except OSError:
                exe = ""
            cmd = (entry / "cmdline").read_bytes().replace(b"\0", b" ").decode(errors="replace")
            found[int(entry.name)] = (ppid, exe, cmd)
        except (OSError, ValueError, IndexError):
            continue
    return found


def ancestors_of_me(procs):
    out, pid = set(), os.getpid()
    while pid in procs and pid not in out:
        out.add(pid)
        pid = procs[pid][0]
    return out


def tree(root, match):
    """The root process, its children at any depth, and any process whose program or command line has `match`."""
    procs = processes()
    skip = ancestors_of_me(procs)
    chosen = set()
    if root in procs:
        chosen.add(root)
    changed = True
    while changed:
        changed = False
        for pid, (ppid, _, _) in procs.items():
            if ppid in chosen and pid not in chosen and pid not in skip:
                chosen.add(pid)
                changed = True
    for pid, (_, exe, cmd) in procs.items():
        if pid not in skip and match and (match in exe or match in cmd):
            chosen.add(pid)
    return chosen


def memory(pids):
    """Resident (RSS) and proportional (PSS) memory of these processes, in kilobytes."""
    rss = pss = 0
    for pid in pids:
        try:
            for line in (Path(f"/proc/{pid}/status")).read_text().splitlines():
                if line.startswith("VmRSS:"):
                    rss += int(line.split()[1])
            for line in (Path(f"/proc/{pid}/smaps_rollup")).read_text().splitlines():
                if line.startswith("Pss:"):
                    pss += int(line.split()[1])
        except OSError:
            continue
    return rss, pss


def window_exists(title):
    return subprocess.run(["xdotool", "search", "--name", title], capture_output=True,
                          stdin=subprocess.DEVNULL).returncode == 0


def stop(pids):
    for pid in pids:
        try:
            os.kill(pid, signal.SIGTERM)
        except OSError:
            pass
    end = time.time() + 5
    while time.time() < end and any(Path(f"/proc/{p}").exists() for p in pids):
        time.sleep(0.1)
    for pid in pids:
        try:
            os.kill(pid, signal.SIGKILL)
        except OSError:
            pass


def one_run(args, run_index, work):
    home = work / f"home-{run_index}"
    env = dict(os.environ, CAIUS_HOME=str(home))
    log = work / f"app-{run_index}.log"
    start = time.perf_counter()
    with open(log, "w") as out:
        proc = subprocess.Popen([args.app], env=env, stdin=subprocess.DEVNULL, stdout=out, stderr=out,
                                start_new_session=True)
    window_ms = None
    while time.perf_counter() - start < 120:
        if window_exists(args.title):
            window_ms = (time.perf_counter() - start) * 1000
            break
        if proc.poll() is not None and not window_exists(args.title):
            sys.exit(f"{args.label}: the app exited before its window was shown:\n{log.read_text()[-2000:]}")
        time.sleep(0.1)
    if window_ms is None:
        stop(tree(proc.pid, args.match))
        sys.exit(f"{args.label}: no window named {args.title} after 120 s")

    samples = []
    settled_ms = None
    while time.perf_counter() - start < 120:
        time.sleep(1)
        samples.append(memory(tree(proc.pid, args.match)))
        last = samples[-3:]
        if len(last) == 3:
            rss = [s[0] for s in last]
            if max(rss) <= min(rss) * 1.02:
                settled_ms = (time.perf_counter() - start) * 1000
                break
    if settled_ms is None:
        settled_ms = (time.perf_counter() - start) * 1000
    settled = memory(tree(proc.pid, args.match))

    time.sleep(10)
    idle = memory(tree(proc.pid, args.match))
    stop(tree(proc.pid, args.match))
    return {"window": window_ms, "settled": settled_ms, "rss": settled[0], "pss": settled[1],
            "idle_pss": idle[1]}


def summarise(label, runs):
    def row(name, unit, values, scale=1.0):
        values = [v * scale for v in values]
        return {"workload": f"{label} {name}", "unit": unit, "runs": len(values),
                "median": round(statistics.median(values), 1), "min": round(min(values), 1),
                "max": round(max(values), 1)}

    mb = 1 / 1024
    return [
        row("window shown", "ms", [r["window"] for r in runs]),
        row("settled", "ms", [r["settled"] for r in runs]),
        row("memory settled, RSS", "MB", [r["rss"] for r in runs], mb),
        row("memory settled, PSS", "MB", [r["pss"] for r in runs], mb),
        row("memory idle, PSS", "MB", [r["idle_pss"] for r in runs], mb),
    ]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--app", required=True)
    ap.add_argument("--title", required=True, help="the window title to wait for")
    ap.add_argument("--match", default="", help="a word in the program path or command line of every process it starts")
    ap.add_argument("--label", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--runs", type=int, default=3)
    args = ap.parse_args()

    if not shutil.which("xdotool"):
        sys.exit("xdotool is needed to find the window")
    out = Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="desktop-"))
    runs = []
    try:
        for i in range(args.runs):
            runs.append(one_run(args, i, work))
    finally:
        shutil.rmtree(work, ignore_errors=True)
    rows = summarise(args.label, runs)
    slug = args.label.replace(" ", "-")
    (out / f"{slug}.json").write_text(json.dumps(rows, indent=2) + "\n")
    print(f"Benchmark finished: {args.label}, {args.runs} runs. Results are in {out}.")


if __name__ == "__main__":
    main()
