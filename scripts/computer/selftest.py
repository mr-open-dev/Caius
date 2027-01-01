#!/usr/bin/env python3
"""Runs Caius through its command line on a fresh computer and records each check.

Usage: selftest.py WORKDIR
Needs CAIUS_HOME and PATH set (the caius and caiusd binaries). Writes a table to
GITHUB_STEP_SUMMARY when it is set, and one notice per check.
Exits 1 if any check fails, so the run shows red.
"""
import os
import pathlib
import subprocess
import sys

WORK = pathlib.Path(sys.argv[1]).resolve()
WORK.mkdir(parents=True, exist_ok=True)
results = []


def run(args, timeout=900, cwd=None, stdin=None):
    try:
        p = subprocess.run(args, capture_output=True, text=True, timeout=timeout, cwd=cwd, input=stdin)
        return p.returncode, (p.stdout + p.stderr)
    except subprocess.TimeoutExpired as e:
        return 124, f"timed out after {timeout}s: {e.stdout or ''}"


def check(name, ok, detail):
    results.append((name, ok, detail))
    tail = " ".join(str(detail).split())[-300:]
    print(f"{'PASS' if ok else 'FAIL'} {name}: {tail}", flush=True)


def ask(prompt):
    return run(["caius", "--print", "-C", str(WORK), prompt])


# 1. The computer itself
code, out = run(["caius", "doctor"])
check("doctor", code == 0, out)
code, out = run(["caius", "provider", "list"])
check("provider list shows the model", code == 0 and ("local" in out or "gemini" in out), out)

# 2. The model answers
code, out = ask("Reply with exactly the word pong and nothing else.")
check("model answers a prompt", code == 0 and "pong" in out.lower(), out)

# 3. Skills: preinstalled list, enable one, install from a folder, use one
code, out = run(["caius", "skill", "list"])
check("preinstalled skills are listed", code == 0 and out.count("preinstalled") > 300, f"{out.count('preinstalled')} lines")
code, out = run(["caius", "skill", "enable", "grill-me", "--yes"])
check("enable a preinstalled skill", code == 0, out)
src = WORK / "skill-src" / "my-test-skill"
src.mkdir(parents=True, exist_ok=True)
(src / "SKILL.md").write_text(
    "---\nname: my-test-skill\ndescription: Answers with the word banana when asked for a test word.\n---\n\n"
    "When asked for the test word, answer banana.\n",
    encoding="utf-8",
)
code, out = run(["caius", "skill", "add", str(src)])
check("install a skill from a folder", code == 0, out)
code, out = run(["caius", "skill", "list"])
check("installed skill appears in the list", "my-test-skill" in out, out[-200:])
code, out = ask("Use the my-test-skill skill: what is the test word? Answer with the word only.")
check("a prompt runs with a skill", code == 0 and "banana" in out.lower(), out)

# 4. Files and commands
(WORK / "notes.txt").write_text("the secret word is lantern\n", encoding="utf-8")
code, out = ask("Read notes.txt and reply with the secret word only.")
check("read a file", code == 0 and "lantern" in out.lower(), out)
code, out = ask("Create a file named hello.txt whose content is exactly: hello from caius")
ok = (WORK / "hello.txt").exists() and "hello from caius" in (WORK / "hello.txt").read_text(errors="replace")
check("make a file", ok, out)
code, out = ask("Edit notes.txt: replace lantern with candle.")
ok = "candle" in (WORK / "notes.txt").read_text(errors="replace")
check("edit a file", ok, out)
code, out = ask("Run the shell command: echo command-ok > cmd.txt")
ok = (WORK / "cmd.txt").exists() and "command-ok" in (WORK / "cmd.txt").read_text(errors="replace")
check("run a command", ok, out)

# 5. Web
code, out = ask("Call the web_fetch tool with the url https://example.com. Then reply with the heading text of that page only.")
check("fetch a web page", code == 0 and "example domain" in out.lower(), out)

# 6. Memory, sessions, MCP, usage, export
code, out = run(["caius", "memory", "list"])
check("memory list", code == 0, out)
code, out = run(["caius", "session", "list"])
check("session list", code == 0, out)
code, out = run(["caius", "mcp", "list"])
check("mcp list", code == 0, out)
code, out = run(["caius", "usage"])
check("usage", code == 0, out)
exp = WORK / "export"
code, out = run(["caius", "export", str(exp)])
check("export", code == 0, out)

passed = sum(1 for _, ok, _ in results if ok)
print(f"\n{passed} of {len(results)} checks passed", flush=True)
# One annotation with every check: GitHub shows only the first few notices of a step.
def short(text):
    # Drop the "!" warning lines, then keep the end, where the answer and the reason are.
    kept = [ln for ln in str(text).splitlines() if not ln.lstrip().startswith("!")]
    return " ".join(" ".join(kept).split())[-260:]


lines = [f"{'PASS' if ok else 'FAIL'} {name}" + ("" if ok else f" -- {short(detail)}") for name, ok, detail in results]
body = f"{passed} of {len(results)} checks passed%0A" + "%0A".join(lines)
print(f"::notice title=Caius computer checks::{body}", flush=True)
summary = os.environ.get("GITHUB_STEP_SUMMARY")
if summary:
    with open(summary, "a", encoding="utf-8") as f:
        f.write(f"## Caius computer checks: {passed} of {len(results)} passed\n\n| Check | Result |\n|---|---|\n")
        for name, ok, detail in results:
            f.write(f"| {name} | {'pass' if ok else 'FAIL'} |\n")
sys.exit(0 if passed == len(results) else 1)
