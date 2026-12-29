#!/usr/bin/env python3
"""Shows the end of a log as one GitHub error annotation (the run page shows only a few lines otherwise).

Usage: annotate_log.py TITLE LOGFILE [LINES]
"""
import sys

title, path = sys.argv[1], sys.argv[2]
lines = int(sys.argv[3]) if len(sys.argv) > 3 else 40
text = open(path, errors="replace").read().splitlines()[-lines:]
body = "%0A".join(line.replace("%", "%25").replace("\r", "") for line in text)
print("::error title=%s::%s" % (title, body))
