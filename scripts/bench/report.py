#!/usr/bin/env python3
"""Writes BENCHMARK.md from the benchmark JSON files: every row, the method, and the versions tested.

Usage: report.py OUT.md DIR [DIR ...]   (each DIR is searched for *.json result files)
"""
import datetime
import glob
import json
import os
import sys

out, dirs = sys.argv[1], sys.argv[2:]
rows = []
for d in dirs:
    for path in sorted(glob.glob(os.path.join(d, "**", "*.json"), recursive=True)):
        try:
            data = json.load(open(path))
        except ValueError:
            continue
        if isinstance(data, list):
            rows.extend(r for r in data if isinstance(r, dict) and "workload" in r)

server = os.environ.get("GITHUB_SERVER_URL", "https://github.com")
repo = os.environ.get("GITHUB_REPOSITORY", "mr-open-dev/Caius")
run = os.environ.get("GITHUB_RUN_ID", "")
sha = os.environ.get("GITHUB_SHA", "")[:7]
lines = [
    "# Caius benchmark results",
    "",
    "Generated %s by the Speed workflow." % datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d %H:%M UTC"),
    "",
    "- Commit: %s" % (("[%s](%s/%s/commit/%s)" % (sha, server, repo, sha)) if sha else "unknown"),
    "- Run: %s" % (("[%s](%s/%s/actions/runs/%s)" % (run, server, repo, run)) if run else "unknown"),
    "- Runner: GitHub-hosted ubuntu-24.04 (shared machine, so numbers vary between runs)",
    "- Tools: Claude Code 2.1.358 (npm `@anthropic-ai/claude-code`), Claude Desktop from the Linux beta apt repository (latest at run time), fast-anything 4.0.1 (`@el4cteo/fast-anything`), Node 24, Rust stable",
    "",
    "## Method",
    "",
    "- **CLI:** the same workload is run through Caius and through Claude Code, with a mock model server, so the reply time is measured without a network model. Each row is the median of 11 runs, with the min and max.",
    "- **Desktop:** Caius desktop (Tauri) and Claude Desktop are started on a virtual screen. \"window shown\" is the time until the window appears. \"settled\" is the time until memory stops changing. Memory is measured for the whole process tree, including Caius's `serve` daemon and Claude Desktop's Electron children. Median of 3 runs. No message is sent to the desktop apps, so desktop reply time is not measured.",
    "- **Memory columns:** RSS adds up the resident memory of each process, so shared libraries count once per process. PSS splits shared memory between the processes that use it, and is the better total.",
    "- **fast-anything:** the commands run under `fast-anything resources`, which takes medians of whole-command runs interleaved with a control.",
    "",
    "## Results",
    "",
    "| Workload | Unit | Median | Min | Max | Runs |",
    "|---|---|---:|---:|---:|---:|",
]
for r in rows:
    lines.append("| %s | %s | %s | %s | %s | %s |" % (r["workload"], r["unit"], r["median"], r["min"], r["max"], r["runs"]))
lines += [
    "",
    "Rows that start with \"daemon file\" are the biggest files in the Caius daemon's memory (resident pages), to show what takes the memory.",
    "",
    "## Limits",
    "",
    "- One shared CI machine: compare the rows within a run, not across runs.",
    "- The mock model server means the reply times show Caius and Claude Code's own work, not model latency.",
    "- Desktop reply time is not measured. Claude Desktop's memory includes its built-in Claude Code.",
]
open(out, "w").write("\n".join(lines) + "\n")
print("Wrote %s with %d rows" % (out, len(rows)))
