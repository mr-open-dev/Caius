#!/usr/bin/env python3
"""Prints each benchmark row as a GitHub annotation, so the numbers show on the run page."""
import json
import sys

for r in json.load(open(sys.argv[1])):
    print("::notice title=%s::median %s ms, min %s ms, max %s ms (%s runs)"
          % (r["workload"], r["median_ms"], r["min_ms"], r["max_ms"], r["runs"]))
