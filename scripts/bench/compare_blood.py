#!/usr/bin/env python3
"""Times the Blood port of Caius against the original Rust Caius on the same workload.

Both binaries answer the same prompt through the same local mock model server
(scripts/bench/mock_model.py), each with its own CAIUS_HOME, so the only difference
between the two rows is the language the tool is written in.

Workloads (each run is a whole command, as a user would start it):
  startup  - print the version and exit
  reply    - answer one message ("Say hello.") through the mock model server

Time: runs are interleaved (caius, blood, caius, blood, ...) so drift on the shared runner
affects both alike. Memory: peak resident memory (RSS) of the answering process, read from GNU
`time -f %M`, which reports the child's own high-water mark. A `wait4` rusage from this Python
process would not do: Linux starts a child's `ru_maxrss` at the forking parent's RSS (~23 MB for
the interpreter), so it would report this script instead of the tool. Without GNU time the memory
column is left empty rather than guessed.

A run only counts when the output holds the expected reply and the model server got the request.

Usage: compare_blood.py --caius PATH --blood PATH [--runs 11] [--out DIR] [--port 8765]
"""
import argparse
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
PROMPT = "Say hello."
EXPECTED = "same fixed benchmark answer"


def gnu_time():
    """Path to GNU `time`, or None when this machine has no such program."""
    for candidate in ("/usr/bin/time", shutil.which("time")):
        if candidate and Path(candidate).is_file() and os.access(candidate, os.X_OK):
            return candidate
    return None


def peak_memory_kb(tool, cmd, env, cwd, repeats=3):
    """Median peak RSS of `cmd`, measured by GNU time; None when the tool is missing."""
    time_bin = gnu_time()
    if time_bin is None:
        return None
    with tempfile.TemporaryDirectory() as scratch:
        readings = []
        for index in range(repeats):
            report = Path(scratch) / f"rss-{tool}-{index}.txt"
            done = subprocess.run([time_bin, "-f", "%M", "-o", str(report), "--"] + cmd,
                                  env=env, cwd=cwd, stdin=subprocess.DEVNULL,
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            if done.returncode != 0 or not report.exists():
                continue
            for line in reversed(report.read_text().splitlines()):
                if line.strip().isdigit():
                    readings.append(int(line.strip()))
                    break
        return statistics.median(readings) if readings else None


class Run:
    """The result of one whole command."""

    def __init__(self, elapsed_ms, returncode, stdout, stderr, peak_kb=None):
        self.elapsed_ms = elapsed_ms
        self.returncode = returncode
        self.stdout = stdout
        self.stderr = stderr
        self.peak_kb = peak_kb


def wait_for(url, seconds=30):
    end = time.time() + seconds
    while time.time() < end:
        try:
            urllib.request.urlopen(url, timeout=1).read()
            return
        except Exception:
            time.sleep(0.1)
    sys.exit(f"the model server did not start at {url}")


def timed(cmd, env, cwd):
    """Runs the command to the end and returns how long it took (its rusage is not used: see above)."""
    with tempfile.TemporaryFile() as fo, tempfile.TemporaryFile() as fe:
        start = time.perf_counter()
        proc = subprocess.Popen(cmd, env=env, cwd=cwd, stdin=subprocess.DEVNULL,
                                stdout=fo, stderr=fe)
        _, status, usage = os.wait4(proc.pid, 0)
        elapsed = (time.perf_counter() - start) * 1000
        fo.seek(0)
        fe.seek(0)
        return Run(elapsed, os.waitstatus_to_exitcode(status),
                   fo.read().decode(errors="replace"),
                   fe.read().decode(errors="replace"), None)


def requests_logged(log):
    return sum(1 for line in log.read_text().splitlines() if line.startswith("POST")) if log.exists() else 0


def stats(values):
    return {
        "median": round(statistics.median(values), 1),
        "min": round(min(values), 1),
        "max": round(max(values), 1),
        "runs": len(values),
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--caius", required=True, help="the original Rust Caius binary")
    ap.add_argument("--blood", required=True, help="the Blood port binary")
    ap.add_argument("--runs", type=int, default=11)
    ap.add_argument("--out", default="blood-bench-results")
    ap.add_argument("--port", type=int, default=8765)
    args = ap.parse_args()

    out = Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    log = out / "mock-requests.log"
    log.write_text("")
    work = Path(tempfile.mkdtemp(prefix="blood-bench-"))
    caius_home = work / "caius-home"
    blood_home = work / "blood-home"
    folder = work / "folder"
    folder.mkdir()

    server = subprocess.Popen(
        [sys.executable, str(HERE / "mock_model.py"), str(args.port), str(log)],
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        start_new_session=True)
    try:
        wait_for(f"http://127.0.0.1:{args.port}/v1/models")

        base = dict(os.environ)
        caius_env = dict(base, CAIUS_HOME=str(caius_home), BENCH_KEY="bench")
        blood_env = dict(base, CAIUS_HOME=str(blood_home), BENCH_KEY="bench")
        url = f"http://127.0.0.1:{args.port}/v1"

        for label, binary, env, home in (
            ("caius", args.caius, caius_env, caius_home),
            ("blood", args.blood, blood_env, blood_home),
        ):
            setup = subprocess.run(
                [binary, "provider", "add", "bench", "--kind", "openai_compatible",
                 "--url", url, "--model", "bench-model", "--key-env", "BENCH_KEY"],
                env=env, cwd=folder, capture_output=True, text=True, stdin=subprocess.DEVNULL)
            if setup.returncode != 0:
                sys.exit(f"{label} provider add failed (exit {setup.returncode}): "
                         f"{setup.stdout[:400]}{setup.stderr[:400]}")
            save = subprocess.run([binary, "provider", "list"], env=env, cwd=folder,
                                  capture_output=True, text=True, stdin=subprocess.DEVNULL)
            if "bench-model" not in (save.stdout + save.stderr):
                sys.exit(f"{label} did not save the provider: {save.stdout[:400]}{save.stderr[:400]}")
            print(f"{label}: provider configured under {home}")

        reply = [PROMPT, "--chat", "--provider", "bench", "--model", "bench-model"]
        caius_reply = [args.caius, "-p"] + reply
        blood_reply = [args.blood, "-p"] + reply

        times = {"caius startup": [], "blood startup": [], "caius reply": [], "blood reply": []}
        failures = []

        def check(name, run, before):
            if run.returncode != 0 or EXPECTED not in run.stdout:
                failures.append(f"{name}: wrong output (exit {run.returncode}) "
                                f"{run.stdout[:200]} {run.stderr[:300]}")
                return False
            if requests_logged(log) <= before:
                failures.append(f"{name}: the model server got no request")
                return False
            return True

        # Warm the page cache for both binaries once, outside the numbers.
        timed([args.caius, "--version"], caius_env, folder)
        timed([args.blood, "--version"], blood_env, folder)
        timed(caius_reply, caius_env, folder)
        timed(blood_reply, blood_env, folder)

        for i in range(args.runs):
            for label, binary, env, cmd in (
                ("caius", args.caius, caius_env, caius_reply),
                ("blood", args.blood, blood_env, blood_reply),
            ):
                version = timed([binary, "--version"], env, folder)
                if version.returncode != 0:
                    sys.exit(f"{label} --version failed (exit {version.returncode}): "
                             f"{version.stdout[:200]}{version.stderr[:300]}")
                times[f"{label} startup"].append(version.elapsed_ms)

                before = requests_logged(log)
                run = timed(cmd, env, folder)
                if check(f"{label} reply (run {i + 1})", run, before):
                    times[f"{label} reply"].append(run.elapsed_ms)

        peak = {
            "caius reply": peak_memory_kb("caius", caius_reply, caius_env, folder),
            "blood reply": peak_memory_kb("blood", blood_reply, blood_env, folder),
        }
        if gnu_time() is None:
            print("::notice::GNU time is missing, so peak memory is not reported")

        if failures:
            for line in failures:
                print(f"::error::{line}")
            sys.exit("the benchmark could not measure both tools: " + "; ".join(failures))

        rows = []
        for label in ("caius", "blood"):
            rows.append({
                "tool": label,
                "workload": "startup",
                "ms": stats(times[f"{label} startup"]),
            })
            row = {
                "tool": label,
                "workload": "reply",
                "ms": stats(times[f"{label} reply"]),
            }
            measured = peak[f"{label} reply"]
            if measured:
                row["peak_memory_mb"] = round(measured / 1024, 1)
            rows.append(row)

        (out / "results.json").write_text(json.dumps(rows, indent=2) + "\n")
        write_summary(out, rows, args)
        for row in rows:
            print(f"{row['tool']:6} {row['workload']:8} {row['ms']['median']:8.1f} ms  "
                  f"(min {row['ms']['min']:.1f}, max {row['ms']['max']:.1f})"
                  + (f"  peak {row['peak_memory_mb']} MB" if "peak_memory_mb" in row else ""))
        print(f"results written to {out}")
    finally:
        server.terminate()
        try:
            server.wait(timeout=5)
        except subprocess.TimeoutExpired:
            server.kill()


def write_summary(out, rows, args):
    by_tool = {}
    for row in rows:
        by_tool.setdefault(row["tool"], {})[row["workload"]] = row

    def cell(tool, workload, key):
        return by_tool.get(tool, {}).get(workload, {}).get("ms", {}).get(key, float("nan"))

    lines = [
        "# Blood port vs original Caius",
        "",
        f"Median of {args.runs} interleaved runs, same machine, same mock model server.",
        "",
        "| workload | Caius (Rust) | Caius (Blood) | Blood / Rust |",
        "| --- | --- | --- | --- |",
    ]
    for workload in ("startup", "reply"):
        rust = cell("caius", workload, "median")
        blood = cell("blood", workload, "median")
        ratio = (blood / rust) if rust else float("nan")
        lines.append(f"| {workload} | {rust:.1f} ms | {blood:.1f} ms | {ratio:.2f}x |")
    lines += [
        "",
        "| workload | tool | median | min | max | peak memory |",
        "| --- | --- | --- | --- | --- | --- |",
    ]
    for row in rows:
        peak = f"{row['peak_memory_mb']} MB" if "peak_memory_mb" in row else "-"
        lines.append(f"| {row['workload']} | {row['tool']} | {row['ms']['median']:.1f} ms "
                     f"| {row['ms']['min']:.1f} ms | {row['ms']['max']:.1f} ms | {peak} |")
    lines += [
        "",
        "Both binaries: `--version` for start-up, then `-p \"Say hello.\" --chat --provider bench "
        "--model bench-model` for a reply, each against `scripts/bench/mock_model.py`.",
        "",
        "Each row is one whole command, as a user starts it: start-up measures process start plus "
        "`--version`, a reply measures process start, the request through the local mock model server, "
        "the answer, and whatever bookkeeping the tool does before it exits.",
        "",
        "The two programs do not do identical work behind that command. The Rust build serves `-p` "
        "through its background daemon (`caiusd`) and records the session, messages and usage in "
        "SQLite; the Blood port answers in-process and keeps its state in one JSON file under "
        "`CAIUS_HOME`. Peak memory comes from GNU `time -f %M` on the answering process, and is left "
        "empty when the runner has no GNU time.",
        "",
    ]
    (out / "summary.md").write_text("\n".join(lines))


if __name__ == "__main__":
    main()
