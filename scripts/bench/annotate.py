#!/usr/bin/env python3
"""Prints the benchmark rows as GitHub annotations, so the numbers show on the run page.

GitHub shows only a few annotations per step, so the rows are grouped into one annotation per group.
"""
import json
import sys

rows = []
for path in sys.argv[1:]:
    rows.extend(json.load(open(path)))


def line(r):
    return "%s: median %s %s (min %s, max %s, %s runs)" % (r["workload"], r["median"], r["unit"], r["min"], r["max"], r["runs"])


groups = {}
for r in rows:
    title = {"ms": "Time", "MB": "Memory"}.get(r["unit"], "Other")
    groups.setdefault(title, []).append(line(r))
for title, lines in groups.items():
    print("::notice title=%s::%s" % (title, "%0A".join(lines)))
