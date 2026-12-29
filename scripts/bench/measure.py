#!/usr/bin/env python3
"""Times and measures memory of Caius and Claude Code on the same workload, against the same local model server.

Workloads (each run is a whole command, as a user would start it):
  startup  - print the version and exit
  reply    - answer one message ("Say hello.") through the mock model server

Time: runs are interleaved (caius, claude, caius, claude, ...) so drift on the machine affects both alike.
Caius is measured twice for replies: "cold" (the background daemon is stopped first, so the
start-up is included, as it is for Claude Code) and "warm" (the daemon is already running).

Memory:
  - peak resident memory (RSS) of each process that answers a message
  - resident memory of the Caius background daemon, right after a reply and after it has been idle for a while

A run only counts when the output holds the expected reply and the model server got the request.

Usage: measure.py --caius PATH --claude PATH [--runs 11] [--out DIR]
"""
import argparse
import fcntl
import json
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
PORT = 8765
PROMPT = "Say hello."
EXPECTED = "same fixed benchmark answer"
IDLE_SECONDS = 3


class Run:
    """The result of one whole command."""

    def __init__(self, elapsed_ms, returncode, stdout, stderr, peak_kb):
        self.elapsed_ms = elapsed_ms
        self.returncode = returncode
        self.stdout = stdout
        self.stderr = stderr
        self.peak_kb = peak_kb


def wait_for(url, seconds=20):
    end = time.time() + seconds
    while time.time() < end:
        try:
            urllib.request.urlopen(url, timeout=1).read()
            return
        except Exception:
            time.sleep(0.1)
    sys.exit(f"the model server did not start at {url}")


def timed(cmd, env, cwd):
    """Runs the command to the end. Output goes to files, not pipes, so nothing can block.

    wait4 gives the process's own peak memory (ru_maxrss, in kilobytes on Linux).
    """
    with tempfile.TemporaryFile() as fo, tempfile.TemporaryFile() as fe:
        start = time.perf_counter()
        proc = subprocess.Popen(cmd, env=env, cwd=cwd, stdin=subprocess.DEVNULL, stdout=fo, stderr=fe)
        _, status, usage = os.wait4(proc.pid, 0)
        elapsed = (time.perf_counter() - start) * 1000
        fo.seek(0)
        fe.seek(0)
        return Run(elapsed, os.waitstatus_to_exitcode(status), fo.read().decode(errors="replace"),
                   fe.read().decode(errors="replace"), usage.ru_maxrss)


def stop_daemon(caius, env, cwd, home):
    """Stops the Caius background daemon and waits until its process has really exited.

    `caius stop` can return, and the connection file can disappear, while the old daemon is still
    shutting down and still holds its lock. The next cold start then fails with "already running".
    So this waits for the daemon's own lock (data/daemon.lock, taken with flock) to be free.
    """
    subprocess.run([caius, "stop"], env=env, cwd=cwd, capture_output=True, text=True, stdin=subprocess.DEVNULL)
    lock_path = Path(home) / "data" / "daemon.lock"
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    for _ in range(300):
        with open(lock_path, "a") as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                fcntl.flock(lock, fcntl.LOCK_UN)
                return
            except BlockingIOError:
                pass
        time.sleep(0.05)
    sys.exit("the Caius daemon did not exit")


def daemon_memory(caius):
    """Memory of the running Caius daemon(s), in kilobytes: resident (VmRSS), peak (VmHWM),
    heap and other anonymous memory (RssAnon), and memory that comes from program files (RssFile).

    Finds processes whose program is the same caius binary and whose command line is `serve`.
    Returns None when no daemon is running.
    """
    real = os.path.realpath(caius)
    current = peak = anon = file_backed = 0
    found = False
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            if os.readlink(entry / "exe") != real:
                continue
            if b"serve" not in (entry / "cmdline").read_bytes():
                continue
            status = (entry / "status").read_text()
        except OSError:
            continue
        found = True
        for line in status.splitlines():
            if line.startswith("VmRSS:"):
                current += int(line.split()[1])
            elif line.startswith("VmHWM:"):
                peak += int(line.split()[1])
            elif line.startswith("RssAnon:"):
                anon += int(line.split()[1])
            elif line.startswith("RssFile:"):
                file_backed += int(line.split()[1])
    return {"rss": current, "peak": peak, "anon": anon, "file": file_backed} if found else None


def daemon_files(caius, top=5):
    """The biggest files in the daemon's memory (resident pages), in MB, to see what takes the memory."""
    real = os.path.realpath(caius)
    per_file = {}
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            if os.readlink(entry / "exe") != real or b"serve" not in (entry / "cmdline").read_bytes():
                continue
            lines = (entry / "smaps").read_text().splitlines()
        except OSError:
            continue
        current = None
        for line in lines:
            parts = line.split()
            if parts and "-" in parts[0] and len(parts) >= 5 and not line.startswith(("Rss", "Pss")):
                current = parts[5] if len(parts) >= 6 else "[anonymous]"
            elif line.startswith("Rss:") and current:
                per_file[current] = per_file.get(current, 0) + int(parts[1])
    biggest = sorted(per_file.items(), key=lambda kv: -kv[1])[:top]
    return [(Path(name).name if "/" in name else name, kb) for name, kb in biggest]


def requests_logged(log):
    return sum(1 for line in log.read_text().splitlines() if line.startswith("POST")) if log.exists() else 0


def median(values):
    return round(statistics.median(values), 1)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--caius", required=True)
    ap.add_argument("--claude", required=True)
    ap.add_argument("--runs", type=int, default=11)
    ap.add_argument("--out", default="bench-results")
    args = ap.parse_args()

    out = Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    log = out / "mock-requests.log"
    log.write_text("")
    work = Path(tempfile.mkdtemp(prefix="bench-"))
    home = work / "caius-home"
    claude_conf = work / "claude-config"
    folder = work / "folder"
    folder.mkdir()

    server = subprocess.Popen(
        [sys.executable, str(HERE / "mock_model.py"), str(PORT), str(log)],
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        start_new_session=True)
    try:
        wait_for(f"http://127.0.0.1:{PORT}/v1/models")

        base = dict(os.environ)
        caius_env = dict(base, CAIUS_HOME=str(home), BENCH_KEY="bench")
        claude_env = dict(base, ANTHROPIC_BASE_URL=f"http://127.0.0.1:{PORT}", ANTHROPIC_API_KEY="bench",
                          CLAUDE_CONFIG_DIR=str(claude_conf), DISABLE_AUTOUPDATER="1",
                          CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1", DISABLE_TELEMETRY="1")

        setup = subprocess.run([args.caius, "provider", "add", "bench", "--kind", "openai_compatible",
                                "--url", f"http://127.0.0.1:{PORT}/v1", "--model", "bench-model",
                                "--key-env", "BENCH_KEY"], env=caius_env, cwd=folder,
                               capture_output=True, text=True, stdin=subprocess.DEVNULL)
        if setup.returncode != 0:
            sys.exit(f"caius provider add failed: {setup.stdout}{setup.stderr}")

        caius_reply = [args.caius, "-p", PROMPT, "--chat", "--provider", "bench", "--model", "bench-model"]
        claude_reply = [args.claude, "-p", PROMPT, "--model", "sonnet"]

        files_seen = []
        times = {"caius startup": [], "claude startup": [], "caius reply cold": [],
                 "claude reply": [], "caius reply warm": []}
        memory = {"caius reply cold (client)": [], "claude reply (process)": [],
                  "caius reply warm (client)": [], "caius daemon after reply": [],
                  "caius daemon idle": [], "caius daemon heap after reply": [],
                  "caius daemon program files after reply": []}

        def check_reply(name, run, before):
            if run.returncode != 0 or EXPECTED not in run.stdout:
                sys.exit(f"{name}: wrong output (exit {run.returncode}): {run.stdout[:200]} {run.stderr[:300]}")
            if requests_logged(log) <= before:
                sys.exit(f"{name}: the model server got no request")
            times[name].append(run.elapsed_ms)

        # Warm the caches once, outside the numbers.
        timed([args.caius, "--version"], caius_env, folder)
        timed([args.claude, "--version"], claude_env, folder)
        timed(caius_reply, caius_env, folder)
        stop_daemon(args.caius, caius_env, folder, home)

        for _ in range(args.runs):
            r = timed([args.caius, "--version"], caius_env, folder)
            if r.returncode != 0:
                sys.exit("caius --version failed")
            times["caius startup"].append(r.elapsed_ms)
            r = timed([args.claude, "--version"], claude_env, folder)
            if r.returncode != 0:
                sys.exit("claude --version failed")
            times["claude startup"].append(r.elapsed_ms)

            stop_daemon(args.caius, caius_env, folder, home)
            before = requests_logged(log)
            r = timed(caius_reply, caius_env, folder)
            check_reply("caius reply cold", r, before)
            memory["caius reply cold (client)"].append(r.peak_kb)
            mem = daemon_memory(args.caius)
            if mem and not files_seen:
                files_seen.extend(daemon_files(args.caius))
            if mem:
                memory["caius daemon after reply"].append(mem["rss"])
                memory["caius daemon heap after reply"].append(mem["anon"])
                memory["caius daemon program files after reply"].append(mem["file"])
            time.sleep(IDLE_SECONDS)
            mem = daemon_memory(args.caius)
            if mem:
                memory["caius daemon idle"].append(mem["rss"])

            before = requests_logged(log)
            r = timed(claude_reply, claude_env, folder)
            check_reply("claude reply", r, before)
            memory["claude reply (process)"].append(r.peak_kb)

            before = requests_logged(log)
            r = timed(caius_reply, caius_env, folder)
            check_reply("caius reply warm", r, before)
            memory["caius reply warm (client)"].append(r.peak_kb)

        stop_daemon(args.caius, caius_env, folder, home)

        rows = []
        for name, values in times.items():
            rows.append({"workload": name, "unit": "ms", "runs": len(values), "median": median(values),
                         "min": round(min(values), 1), "max": round(max(values), 1)})
        for name, values in memory.items():
            if not values:
                continue
            rows.append({"workload": name, "unit": "MB", "runs": len(values),
                         "median": round(statistics.median(values) / 1024, 1),
                         "min": round(min(values) / 1024, 1), "max": round(max(values) / 1024, 1)})
        for name, kb in files_seen:
            rows.append({"workload": f"daemon file {name}", "unit": "MB", "runs": 1,
                         "median": round(kb / 1024, 1), "min": round(kb / 1024, 1), "max": round(kb / 1024, 1)})
        size = os.path.getsize(os.path.realpath(args.caius)) / 1024 / 1024
        rows.append({"workload": "caius binary size", "unit": "MB", "runs": 1,
                     "median": round(size, 1), "min": round(size, 1), "max": round(size, 1)})
        (out / "results.json").write_text(json.dumps(rows, indent=2) + "\n")

        lines = ["## Caius vs Claude Code, same workload", "",
                 f"Prompt `{PROMPT}`, one fixed reply from a local model server, {args.runs} interleaved runs each. "
                 "Lower is better. Each row is a whole command, from start to exit. "
                 "Memory is the peak resident size (RSS) of each process; the daemon row is what Caius keeps running.", "",
                 "| Workload | Median | Min | Max | Runs |", "| --- | --: | --: | --: | --: |"]
        for r in rows:
            lines.append(f"| {r['workload']} | {r['median']} {r['unit']} | {r['min']} {r['unit']} | "
                         f"{r['max']} {r['unit']} | {r['runs']} |")
        text = "\n".join(lines) + "\n"
        (out / "summary.md").write_text(text)
        # The table goes to the results files. Stdout stays the same on every run, which fast-anything requires.
        print(f"Benchmark finished: {args.runs} runs of each workload. Results are in {out}.")
        summary = os.environ.get("GITHUB_STEP_SUMMARY")
        if summary:
            with open(summary, "a") as f:
                f.write(text)
    finally:
        server.terminate()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
