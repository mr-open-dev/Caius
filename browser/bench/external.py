"""Counts the references in saved pages that still point at other hosts: the network, not the engine.
Usage: python3 external.py <folder with saved pages> [--hosts]
With --hosts, prints each other host once, for blocking it on the benchmark machine."""
import collections
import glob
import re
import sys

site = sys.argv[1]
if "--hosts" in sys.argv:
    seen = set()
    for page in glob.glob(site + "/**/*.html", recursive=True):
        text = open(page, encoding="utf-8", errors="ignore").read()
        seen.update(re.findall(r'(?:src|href)=["\']https?://([^/"\'\s:]+)', text))
    for host in sorted(seen):
        print(host)
    sys.exit(0)
for page in sorted(glob.glob(site + "/**/*.html", recursive=True)):
    text = open(page, encoding="utf-8", errors="ignore").read()
    hosts = collections.Counter(re.findall(r'(?:src|href)=["\']https?://([^/"\'\s]+)', text))
    print(page.replace(site, ""), "external refs:", sum(hosts.values()), dict(hosts.most_common(5)))
