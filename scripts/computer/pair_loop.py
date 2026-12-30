#!/usr/bin/env python3
"""Keeps a Caius computer open for pairing, for a number of minutes.

Runs `caius device pair` inside a pseudo-terminal, prints each new pairing code as a
GitHub notice, and answers the check-code question with yes, so that no person is needed
at the runner. Each code works once and expires after five minutes (caius-remote INVITE_TTL).

Usage: pair_loop.py MINUTES SCOPES
"""
import os
import pty
import re
import select
import subprocess
import sys
import time

CODE = re.compile(r"caius-pair:[A-Za-z0-9_-]+")
CONFIRM = "Does the device show the same code?"


def notice(text):
    print(f"::notice title=Pairing code::{text}", flush=True)


def report_tail(buf, why):
    """The end of the CLI output, as a notice, so that a failure can be read in the run."""
    tail = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", buf)[-1500:]
    notice(f"{why}. Output end: " + tail.replace("\r", "").replace("\n", " | "))


def pair_once(scopes, deadline):
    started = time.time()
    master, slave = pty.openpty()
    proc = subprocess.Popen(
        ["caius", "device", "pair", "--scopes", scopes],
        stdin=slave,
        stdout=slave,
        stderr=slave,
        close_fds=True,
        start_new_session=True,
    )
    os.close(slave)
    buf = ""
    code = None
    answered = False
    while time.time() < deadline:
        if code is None and time.time() - started > 90:
            report_tail(buf, "No pairing code after 90 seconds")
            break
        ready, _, _ = select.select([master], [], [], 1.0)
        if master in ready:
            try:
                chunk = os.read(master, 4096).decode("utf-8", errors="replace")
            except OSError:
                break
            if not chunk:
                break
            buf += chunk
            sys.stdout.write(chunk)
            sys.stdout.flush()
            if code is None:
                m = CODE.search(buf)
                if m:
                    code = m.group(0)
                    notice(f"{code}  (works once, expires in 5 minutes; paste it with: caius remote pair '{code}')")
            if not answered and CONFIRM in buf:
                os.write(master, b"y\n")
                answered = True
        if proc.poll() is not None and not ready:
            break
    if proc.poll() is None:
        proc.kill()
    proc.wait()
    if code is None:
        report_tail(buf, f"No code this round (exit {proc.returncode})")
    os.close(master)
    return proc.returncode


def main():
    minutes = float(sys.argv[1])
    scopes = sys.argv[2] if len(sys.argv) > 2 else "view,chat"
    deadline = time.time() + minutes * 60
    round_no = 0
    while time.time() < deadline - 10:
        round_no += 1
        print(f"--- pairing round {round_no}", flush=True)
        notice(f"Pairing round {round_no} started")
        pair_once(scopes, deadline)
        time.sleep(2)
    print("Pairing window closed.", flush=True)


if __name__ == "__main__":
    main()
