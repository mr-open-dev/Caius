# Caius browser: measured results

Run `52581158841` on GitHub (Ubuntu 24.04 runner, 2 cores), commit `e98487a` with the formatting from `8534db3`.
Pages were saved once and served from the same machine, so the network does not change the numbers. Scripts off.

## fast-anything 4.0.1, 5 runs, median (whole command)

| Page | Caius browser | Caius peak memory | Chrome headless shell |
|---|---|---|---|
| Hacker News | **59 ms** | 61 MiB | 299 ms |
| docs.rs serde | **120 ms** | 138 MiB | 370 ms |
| rust-lang.org | **100 ms** | 112 MiB | 340 ms |
| Wikipedia Rust | **344 ms** | 153 MiB | 654 ms |

Chrome's memory is not shown by fast-anything here, because it runs behind a wrapper. The interleaved run below measured it.

## Interleaved comparison, 5 runs, median (memory is PSS)

| Page | Caius, scripts off | Caius, scripts on | Chrome headless shell | Chrome |
|---|---|---|---|---|
| Hacker News | 103 ms, 53 MB | 185 ms, 74 MB | 389 ms, 207 MB | 994 ms, 455 MB |
| docs.rs serde | 269 ms, 159 MB | 345 ms, 140 MB | 575 ms, 242 MB | 1256 ms, 488 MB |
| rust-lang.org | 412 ms, 106 MB | 440 ms, 106 MB | 437 ms, 222 MB | 1046 ms, 469 MB |
| Wikipedia Rust | 369 ms, 150 MB | 1282 ms, 178 MB | 810 ms, 285 MB | 1576 ms, 535 MB |

## What was wrong, and what fixed it

- **1-second stalls.** The browser opened up to 24 connections to one host. Python's test server queued only 5, so the extra connections were dropped and retried after one second. Fix: at most 6 connections per host (24 in all, as Chrome does), and the benchmark server queues 256.
- **Slow "files" stage.** That stage was the font and stylesheet fetches, not the layout. The per-file trace (`CAIUS_TRACE=1`) showed it.
- **Pictures over 4 megapixels** are refused before decoding, so one photo cannot take 50 MB or more of memory.

## Not measured yet

- Full Chrome with scripts on, against Caius with scripts on, on the same page set: only the interleaved table above.
- Pages with live network, cookies, logins, video, WebGL, canvas-heavy pages. The browser does not support video or WebGL yet.
- Other machines. These numbers are from one GitHub runner.
- The claims in the zip's `BENCHMARK.md` ("2.6 to 5.5 times faster", "154 ms" on docs.rs) were not reproduced in this run. Do not use them.
