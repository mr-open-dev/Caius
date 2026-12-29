#!/usr/bin/env python3
"""Prints each benchmark row as a GitHub annotation, so the numbers show on the run page."""
import json
import sys

for r in json.load(open(sys.argv[1])):
    print("::notice title=%s::median %s %s, min %s, max %s (%s runs)"
          % (r["workload"], r["median"], r["unit"], r["min"], r["max"], r["runs"]))
