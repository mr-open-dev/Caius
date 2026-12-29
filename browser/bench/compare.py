"""Compares caius-browser with Chrome on saved pages: python3 compare.py <folder with saved pages> <caius-browser> <chrome> [headless shell] [runs]
Save pages first, one folder per host: wget -E -H -k -p -P <host> <address>"""
import subprocess, time, os, threading, statistics as st, sys, glob
from http.server import ThreadingHTTPServer, SimpleHTTPRequestHandler
class Q(SimpleHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
site, cb, full = sys.argv[1:4]
hs = sys.argv[4] if len(sys.argv) > 4 and sys.argv[4] != '-' else None
N = int(sys.argv[5]) if len(sys.argv) > 5 else 5
cb = os.path.abspath(cb)
os.chdir(site)
try:
    class S(ThreadingHTTPServer):
        request_queue_size = 256
    srv = S(('127.0.0.1', 8099), Q)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
except OSError:
    pass  # A server is already running for the benchmark.
from urllib.parse import quote
def find(p):
    hits = sorted(glob.glob(p, recursive=True), key=len)
    return 'http://127.0.0.1:8099/' + quote(hits[0]) if hits else None
pages = {'Wikipedia: Rust': find('en.wikipedia.org/**/Rust_*.html'), 'Hacker News': find('news.ycombinator.com/**/index.html'), 'docs.rs: serde': find('docs.rs/**/serde/index.html'), 'rust-lang.org': find('www.rust-lang.org/**/index.html')}
for name in [n for n, u in pages.items() if u is None]:
    print(f'missing, not measured: {name}')
    del pages[name]
def tree(pid):
    kids, seen = [pid], []
    while kids:
        p = kids.pop(); seen.append(p)
        try: kids += [int(x) for t in os.listdir(f'/proc/{p}/task') for x in open(f'/proc/{p}/task/{t}/children').read().split()]
        except OSError: pass
    return seen
def pss(pid):
    try: return int(next(l for l in open(f'/proc/{pid}/smaps_rollup') if l.startswith('Pss:')).split()[1])
    except (OSError, StopIteration): return 0
def run(cmd):
    t = time.perf_counter(); p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); peak = 0
    while p.poll() is None:
        peak = max(peak, sum(pss(x) for x in tree(p.pid))); time.sleep(0.004)
    return (time.perf_counter() - t) * 1000, peak / 1024, p.returncode
tools = {
 'Caius Browser': lambda u: [cb, 'shot', u, '-o', '/tmp/caius.png'],
 'Caius Browser, scripts off': lambda u: [cb, 'shot', u, '-o', '/tmp/caius.png', '--scripts', 'off'],
 'Chrome headless shell': lambda u: [hs, '--no-sandbox', '--hide-scrollbars', '--window-size=1280,800', '--screenshot=/tmp/chrome.png', u],
 'Chrome': lambda u: [full, '--headless=new', '--no-sandbox', '--hide-scrollbars', '--window-size=1280,800', '--screenshot=/tmp/chrome.png', u],
}
if not hs: tools.pop('Chrome headless shell')
out = {}
for name, u in pages.items():
    rows = {k: [] for k in tools}
    for i in range(N + 1):
        for k, f in tools.items():
            r = run(f(u))
            if i: rows[k].append(r)
    out[name] = {k: {'ms': round(st.median(x[0] for x in v)), 'min': round(min(x[0] for x in v)), 'max': round(max(x[0] for x in v)), 'mb': round(st.median(x[1] for x in v)), 'ok': all(x[2] == 0 for x in v)} for k, v in rows.items()}
for n, r in out.items():
    print(n)
    for k, v in r.items(): print(f"  {k:28} {v['ms']:6} ms ({v['min']} to {v['max']})  {v['mb']:5} MB  {'ok' if v['ok'] else 'FAILED'}")
