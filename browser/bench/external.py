"""Counts the references in saved pages that still point at other hosts: the network, not the engine.
Usage: python3 external.py <folder with saved pages>"""
import collections
import glob
import re
import sys

site = sys.argv[1]
for page in sorted(glob.glob(site + "/**/*.html", recursive=True)):
    text = open(page, encoding="utf-8", errors="ignore").read()
    hosts = collections.Counter(re.findall(r'(?:src|href)=["\']https?://([^/"\'\s]+)', text))
    print(page.replace(site, ""), "external refs:", sum(hosts.values()), dict(hosts.most_common(5)))
