#!/usr/bin/env bash
# Starts the local server for the benchmark if it is not running.
if ! curl -s -o /dev/null --max-time 2 http://127.0.0.1:8099/; then
  cd /tmp/work/bench/site
  setsid nohup python3 -m http.server 8099 >/dev/null 2>&1 &
  sleep 1
fi
curl -s -o /dev/null -w "server %{http_code}\n" http://127.0.0.1:8099/news.ycombinator.com/news.ycombinator.com/index.html
