#!/usr/bin/env python3
"""Times Caius and Claude Code on the same workload, against the same local model server.

Workloads (each run is a whole command, as a user would start it):
  startup  - print the version and exit
  reply    - answer one message ("Say hello.") through the mock model server

Runs are interleaved (caius, claude, caius, claude, ...) so drift on the machine affects both alike.
Caius is measured twice for replies: "cold" (the background daemon is stopped first, so the
start-up is included, as it is for Claude Code) and "warm" (the daemon is already running).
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


def wait_for(url, seconds=20):
    end = time.time() + seconds
    while time.time() < end:
        try:
            urllib.request.urlopen(url, timeout=1).read()
            return
        except Exception:
            time.sleep(0.1)
    sys.exit(f"the model server did not start at {url}")


def timed(cmd, env, cwd, stdin_null=True):
    start = time.perf_counter()
    proc = subprocess.run(cmd, env=env, cwd=cwd, capture_output=True, text=True,
                          stdin=subprocess.DEVNULL, timeout=120)
    elapsed = (time.perf_counter() - start) * 1000
    return elapsed, proc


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


def requests_logged(log):
    return sum(1 for line in log.read_text().splitlines() if line.startswith("POST")) if log.exists() else 0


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

        results = {"caius startup": [], "claude startup": [], "caius reply cold": [],
                   "claude reply": [], "caius reply warm": []}

        def check_reply(name, elapsed, proc, before):
            if proc.returncode != 0 or EXPECTED not in proc.stdout:
                sys.exit(f"{name}: wrong output (exit {proc.returncode}): {proc.stdout[:200]} {proc.stderr[:300]}")
            if requests_logged(log) <= before:
                sys.exit(f"{name}: the model server got no request")
            results[name].append(elapsed)

        # Warm the caches once, outside the numbers.
        timed([args.caius, "--version"], caius_env, folder)
        timed([args.claude, "--version"], claude_env, folder)
        timed(caius_reply, caius_env, folder)
        stop_daemon(args.caius, caius_env, folder, home)

        for _ in range(args.runs):
            e, p = timed([args.caius, "--version"], caius_env, folder)
            if p.returncode != 0:
                sys.exit("caius --version failed")
            results["caius startup"].append(e)
            e, p = timed([args.claude, "--version"], claude_env, folder)
            if p.returncode != 0:
                sys.exit("claude --version failed")
            results["claude startup"].append(e)

            stop_daemon(args.caius, caius_env, folder, home)
            before = requests_logged(log)
            e, p = timed(caius_reply, caius_env, folder)
            check_reply("caius reply cold", e, p, before)

            before = requests_logged(log)
            e, p = timed(claude_reply, claude_env, folder)
            check_reply("claude reply", e, p, before)

            before = requests_logged(log)
            e, p = timed(caius_reply, caius_env, folder)
            check_reply("caius reply warm", e, p, before)

        stop_daemon(args.caius, caius_env, folder, home)

        rows = []
        for name, values in results.items():
            rows.append({"workload": name, "runs": len(values), "median_ms": round(statistics.median(values), 1),
                         "min_ms": round(min(values), 1), "max_ms": round(max(values), 1)})
        (out / "results.json").write_text(json.dumps(rows, indent=2) + "\n")

        lines = ["## Caius vs Claude Code, same workload", "",
                 f"Prompt `{PROMPT}`, one fixed reply from a local model server, {args.runs} interleaved runs each. "
                 "Lower is better. Each row is a whole command, from start to exit.", "",
                 "| Workload | Median | Min | Max | Runs |", "| --- | --: | --: | --: | --: |"]
        for r in rows:
            lines.append(f"| {r['workload']} | {r['median_ms']} ms | {r['min_ms']} ms | {r['max_ms']} ms | {r['runs']} |")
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
