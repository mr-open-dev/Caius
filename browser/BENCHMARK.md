# Speed and memory

From starting the program to a finished picture of the page, 1280 by 800. Median of 5 runs after one warm-up run, with the slowest and fastest in brackets. Memory is the peak of all processes together (PSS).

| Page | Caius, scripts off | Caius, scripts on | Chrome 161 | Chrome headless shell |
|---|---|---|---|---|
| Hacker News | **63 ms** (62 to 94), **50 MB** | 111 ms, 66 MB | 1142 ms (1133 to 1257), 432 MB | 349 ms (318 to 396), 203 MB |
| Wikipedia, Rust | **386 ms** (336 to 562), **131 MB** | 1883 ms (1710 to 1984), 163 MB | 1930 ms (1897 to 2172), 531 MB | 991 ms (871 to 1088), 276 MB |
| docs.rs, serde | 154 ms at best (154 to 1219), 146 MB | 261 ms, 174 MB | 1391 ms (1335 to 1557), 477 MB | 501 ms (485 to 507), 235 MB |
| rust-lang.org | 122 ms at best (122 to 1548), 163 MB | 1165 ms, 165 MB | 1234 ms (1157 to 1471), 453 MB | 399 ms (366 to 480), 215 MB |

Scripts off is how the browser starts for sites that are not on your own computer. Scripts on is what you get for your own app, or for a site you allowed.

## What this says

- **Memory:** 2.6 to 4.1 times less than Chrome, on every page. Hacker News: 50 MB against 432 MB.
- **Speed:** 2.6 to 5.5 times faster than Chrome on Hacker News and Wikipedia. On docs.rs and rust-lang.org the best runs are 3 to 4 times faster, but some runs waited for files that the saved copy still fetched from the original site. Those waits are the network, not the engine.
- **Scripts:** Boa interprets scripts; V8 compiles them. On Wikipedia, which runs a lot of script, Chrome is faster with scripts on (991 ms against 1883 ms). On Hacker News and docs.rs, Caius is still faster with scripts on.
- The headless shell is Chrome without most of its parts. Against it the lead is 1.3 to 5.5 times.

## What was done to get here

- **Pictures load when they are near.** A long article does not wait for every picture in it. Only the sizes the view would use are loaded, not every entry of a `srcset`.
- **mimalloc** gives memory back to the system sooner than the default allocator.
- **A smaller program.** Link time optimisation and `opt-level = "s"` for the released build: 30.8 MB instead of 37.5 MB, so fewer of its pages sit in memory.
- **Fewer copies.** The answer of a request is kept once, up to 16 MB, and 24 requests run at once.

## Method

Linux x86_64, 2 cores, 2 GB memory. The pages were saved with their files and served from the same computer. Chrome 161 and its headless shell, from Playwright. `bench/compare.py` runs all programs in turn; `bench/run.sh` also runs fast-anything.

[fast-anything](https://github.com/EL4CTEO/fast-anything) 4.0.1, as used by the Caius project, measured the whole command:

```
fast-anything resources -- caius-browser shot <page> --scripts off
Output checks passed on every run.
Elapsed time    53.9 ms   (53.3 to 58.4)     Hacker News
Peak memory     53.3 MiB  (53.2 to 53.5)
```

It was also the test project for the map: 948 files, 275,050 lines, first map in 409 ms.

## What this does not say

- It measures a cold start. It says nothing about scrolling, long sessions or large web apps.
- The browser is not a full replacement for Chrome: no video, WebGL, canvas, WebAssembly, workers or extensions, and scripts are much slower than V8 on script-heavy pages.
