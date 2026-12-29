#!/usr/bin/env bash
# Measures caius-browser with fast-anything, then against Chrome. Needs the pages in /tmp/work/bench/site.
set -u
export PATH=/tmp/work/bench/n24/bin:$PATH
SITE=/tmp/work/bench/site
BIN=${1:-/tmp/target/release/caius-browser}
OUT=${2:-/tmp/work/bench/report.txt}
: > "$OUT"
pkill -f "http.server 8099" 2>/dev/null
python3 -m http.server 8099 --directory "$SITE" >/dev/null 2>&1 &
sleep 1
pages=(
  "Hacker News|http://127.0.0.1:8099/news.ycombinator.com/news.ycombinator.com/index.html"
  "docs.rs serde|http://127.0.0.1:8099/docs.rs/docs.rs/serde/latest/serde/index.html"
  "rust-lang.org|http://127.0.0.1:8099/www.rust-lang.org/www.rust-lang.org/index.html"
  "Wikipedia Rust|http://127.0.0.1:8099/en.wikipedia.org/en.wikipedia.org/wiki/Rust_(programming_language).html"
)
mkdir -p /tmp/work/bench/fa && cd /tmp/work/bench/fa
git init -q 2>/dev/null; echo "benchmark" > README.md; echo "def main():\n    pass" > main.py; git add -A 2>/dev/null; git -c user.email=a@b.c -c user.name=t commit -qm x 2>/dev/null
echo "== fast-anything 4.0.1, 5 runs, median" | tee -a "$OUT"
for p in "${pages[@]}"; do
  name=${p%%|*}; url=${p#*|}
  echo "-- $name" | tee -a "$OUT"
  fast-anything resources --runs 5 -- "$BIN" shot "$url" -o /tmp/work/bench/fa/shot.png --scripts off 2>&1 |
    grep -E "Elapsed time|Peak memory|CPU time|Output checks" | sed 's/^/   /' | tee -a "$OUT"
done
pkill -f "http.server 8099" 2>/dev/null
echo | tee -a "$OUT"
echo "== against Chrome, 5 runs, median" | tee -a "$OUT"
HS=$(ls -d ~/.cache/ms-playwright/chromium_headless_shell-*/*/*headless*shell 2>/dev/null | head -1)
CH=$(ls -d ~/.cache/ms-playwright/chromium-*/*/chrome 2>/dev/null | head -1)
python3 /home/user/sandbox/newfeutures/bench/compare.py "$SITE" "$BIN" "$CH" "$HS" 5 2>&1 | tee -a "$OUT"
