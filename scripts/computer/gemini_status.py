#!/usr/bin/env python3
"""Prints the first part of a Gemini error body, with the key removed. Usage: gemini_status.py FILE KEY"""
import json
import sys

path, key = sys.argv[1], sys.argv[2]
try:
    d = json.load(open(path))
    e = d[0]["error"] if isinstance(d, list) else d.get("error", d)
    text = str(e.get("message", e))
except Exception as x:  # the body is not JSON
    text = "unreadable: %s" % x
print(text[:400].replace(key, "[key]").replace("\n", " "))
