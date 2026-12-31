# Caius in Blood

A second implementation of the Caius terminal program, its background daemon, the web console and the
desktop shell, written in [Blood](https://github.com/anomalyco/blood) — a pre-alpha, statically typed, native
language with capabilities (`needs`), checked failures (`fails`) and linear file descriptors.

The point of this folder is two things at once:

1. a working, dependency-free port of the CLI surface described in the top-level README, and
2. a side-by-side measurement of what the same program costs in Blood and in Rust
   (`.github/workflows/blood.yml`, `scripts/bench/compare_blood.py`).

Nothing here shares code with `rust/`. It is a re-implementation against the same contract.

---

## What is ported

| Caius surface | Rust source | Blood file |
|---|---|---|
| Command-line entry, `--help`, `--version`, dispatch | `rust/apps/caius-cli/src/main.rs` | `main.blood`, `cli.blood` |
| `-p/--print` answers, `--output json`, `--continue`, `--resume`, `--chat`, `-C` | `rust/apps/caius-cli/src/main.rs`, `print.rs` | `start.blood` |
| `doctor` | `main.rs` | `doctor.blood` |
| `serve`, `stop` (loopback control socket) | `rust/apps/caiusd` | `daemon.blood` |
| `provider list\|add\|omniroute\|test\|models` | `rust/crates/caius-provider` | `provider.blood` |
| `mcp`, `skill`, `memory`, `decision`, `project`, `device`, `remote`, `routine`, `session`, `artifact`, `trust`, `usage`, `export` | `caius-cli`, `caius-store`, `caius-config` | `commands.blood` |
| Session, memory and usage state under `CAIUS_HOME` | `caius-store` (SQLite) | `state.blood` (JSON) |
| Web version | `src/` (Next.js) | `web.blood` |
| Desktop shell: one `ClientMsg` at a time, `artifact:` policy, https-only link check | `rust/apps/caius-app/src/main.rs` | `desktop.blood` |
| Browser policy and page reader: private addresses, trackers, https-first, scripts, fences | `browser/crates/caius-browse/src/policy.rs`, `read.rs` | `browse.blood` |
| Terminal output, control-code stripping | `print.rs` | `fault.blood`, `json.blood` |

Deliberate simplifications, all forced by the toolchain's current first-party stack:

- **Models over cleartext HTTP only.** There is no TLS in this port, so provider URLs must be
  `http://` (a local Ollama, OmniRoute, or the benchmark's mock server). A hostname is fine —
  `connect_url` asks `std.sys.Dns` and dials what it answers, IPv4 or IPv6 — and `https://` is refused
  with a sentence, because nothing here can complete a TLS handshake.
- **State is one JSON file** (`$CAIUS_HOME/data/caius-state.json`) instead of SQLite, and providers
  are authenticated with `--key-env` environment variables instead of the OS keychain.
- **`-p` only.** The interactive full-screen view needs a terminal UI package; without one the
  program prints the answer and exits, and says so when no prompt was given.
- **No tool execution yet.** The Rust CLI runs shell tools under a sandbox with approvals; the Blood
  port records sessions, memory, decisions and usage but does not run commands.
- **The browser is the policy, not the engine.** `browser/crates/caius-browse` on the companion branch
  parses with html5ever, styles with Stylo, lays out with Taffy and Parley, paints with Vello and runs
  scripts with Boa. Blood 0.0.27 has none of that, so `browse.blood` ports the layer that decides what
  may be loaded at all — every address test in `policy.rs`, the tracker list, the address bar, and the
  rule that page text reaches the model as data — plus a single-pass text reader. `file:` inside allowed
  folders is refused here, because deciding it needs a canonical path. What a name points at is checked
  as well as what a name says: the page loader resolves, and refuses an answer that is private when the
  name looked public — the rebinding case this port used to let through.
- **The desktop shell has no window.** `rust/apps/caius-app` is a Tauri binary: the webview needs Node,
  a bundler and a display. Blood 0.0.27 does ship a UI kit (`pkg/ui`, and `pkg/tui` for terminals), but
  adding a third-party-scale dependency to this port is a separate step, so the shell here keeps the
  three commands the window invokes — `ask`, `artifact`, `open_url` — and drops the webview. The window
  itself is therefore **not** what is tested; see "The desktop shell" below.

---

## Build and run

Install the compiler once (Blood 0.0.27 at the time of writing):

```sh
curl -fsSL https://raw.githubusercontent.com/anomalyco/blood/dev/tools/install/install.sh | sh
export PATH="$HOME/.blood/bin:$PATH"
blood --version
```

Then, from this folder:

```sh
blood check                       # typecheck the package
blood lint                        # style and capability lint
blood test                        # the tests in tests.blood
blood build caius.main -o ./caius-blood   # the CLI
blood build caius.web.main -o ./caius-web # the web console
blood build caius.desktop.main -o ./caius-desktop  # the desktop shell
blood build caius.browse.main -o ./caius-browse   # the browser policy and reader

CAIUS_HOME=/tmp/caius ./caius-blood provider add local \
  --kind ollama --url http://127.0.0.1:11434 --model llama3.1 --key-env OLLAMA_KEY
CAIUS_HOME=/tmp/caius ./caius-blood -p "Say hello." --chat
```

`blood run caius.main -- --version` runs the CLI straight from source.

---

## Files

| File | Contents |
|---|---|
| `package.blood` | Manifest: package `caius_blood`, entry `caius.main` |
| `main.blood` | `main`, help text, version, dispatch |
| `cli.blood` | Argument parsing (`Args`), `flag`, `has`, `pos` |
| `start.blood` | Session startup, `-p` printing, JSON output, usage recording |
| `commands.blood` | Every subcommand other than `serve`/`stop`/`doctor` |
| `doctor.blood` | Setup checks |
| `daemon.blood` | `serve` and `stop` over a loopback TCP control socket |
| `provider.blood` | Providers, request bodies, SSE/JSON reply decoding |
| `http.blood` | HTTP/1.1 over `std.sys.Net`: URL splitting, resolution through `std.sys.Dns`, reply parsing |
| `state.blood` | `CAIUS_HOME` paths, JSON state, item helpers, run log |
| `json.blood` | JSON string builders and `std.json.Doc` readers |
| `fault.blood` | `Fault`, terminal output, control-code stripping, file helpers |
| `web.blood` | The web console (`caius.web.main`) |
| `desktop.blood` | The desktop shell (`caius.desktop.main`): routes, artifact policy, link check |
| `browse.blood` | The browser policy (`caius.browse.main`): addresses, trackers, page text |
| `android/` | Gradle wrapper that starts the Blood shell binary on a phone; no Caius logic in it |
| `tests.blood` | Tests for the pure helpers |

---

## Measuring it against Rust

`.github/workflows/blood.yml` has two jobs:

1. **check** — installs Blood 0.0.27 and Clang, runs `blood check`, `blood lint` and `blood test` in
   this folder, then builds `caius-desktop` and drives it over loopback (see "The desktop shell").
2. **speed** — builds `rust/target/release/caius` and `caius-blood`, then runs
   `scripts/bench/compare_blood.py`, which starts `scripts/bench/mock_model.py` once and drives both
   binaries on the same workload:

   * `--version` (start-up),
   * `-p "Say hello." --chat --provider bench --model bench-model` (one reply).

   Runs are interleaved (Rust, Blood, Rust, Blood, …) so a busy runner affects both alike, and a run
   only counts when the expected reply appears and the mock server logged the request. The job writes
   `results.json` and `summary.md`, prints them in the run summary, and uploads them as artifacts.

Run it by hand locally with:

```sh
python3 scripts/bench/compare_blood.py \
  --caius rust/target/release/caius \
  --blood blood/caius-blood \
  --runs 11 --out /tmp/blood-speed
```

### The desktop shell

`caius-desktop` answers the three things `rust/apps/caius-app/src/main.rs` actually exposes, so the CI
job tests the port the way a window would use it:

```sh
CAIUS_HOME=/tmp/caius PORT=3199 ./caius-desktop &      # loopback listener instead of a webview
curl -s localhost:3199/status                          # {"online":true,"daemon":false,…}
curl -s -X POST -d '{"Artifact":{"id":"a-1"}}' localhost:3199/ask
curl -sI localhost:3199/artifact/a-1                   # the artifact response headers
curl -s 'localhost:3199/open?url=https://example.com'  # the link the browser may open
```

`Drive the desktop shell over loopback` in `.github/workflows/blood.yml` runs exactly that: the frame,
`/status` with and without a daemon, `Hello`/`ProviderList`/`ListSessions`/`Artifact` through `/ask`,
a malformed message refused with `400`, `GET /ask` refused with `405`, an artifact served with
`Content-Security-Policy: default-src 'none'`, `X-Content-Type-Options: nosniff` and the right MIME
type, an unknown artifact as `404`, `https` links allowed and `http:`/`file:` links refused, and — because
the phone build shows this page in a WebView — a viewport meta and a button that has a handler. Twenty-three
checks, all passing. The same messages are also answered by unit tests against `caius.desktop.response_for`,
which needs no socket, and `blood test` runs 30 tests in all.

This is **not** a replacement for the window measurement. `speed.yml` builds the real `caius-app` and
times it on a virtual screen with `scripts/bench/desktop.py` (window shown, settled memory, idle
memory); the Blood port has no window to put in front of `xdotool`, so no desktop timing is claimed
for it here.

### The browser policy

`caius-browse` opens a page only after `policy.rs`'s rules have been applied, and prints what the page
says as fenced data:

```sh
./caius-browse --policy                       # verdicts for every address spelling, needs no network
./caius-browse http://127.0.0.1:8799/page.html
./caius-browse http://printer.local/status    # a name is resolved; a public name answering privately is refused
./caius-browse --agent http://127.0.0.1:8799/page.html   # an agent has to ask first: exit 2
```

The CI job runs all three against a local page: it checks the text comes out without markup, styles or
scripts, that the agent is asked before a local address opens, that `javascript:` and `file:` are
refused, and that page text arrives inside the `begin page text` fence.

### The Android build

`.github/workflows/blood-android.yml` cross-compiles the same shell for a phone and uploads an APK:

```sh
blood build caius.desktop.main --target android-arm64 -o ./out/caius-desktop
cp ./out/caius-desktop android/app/src/main/jniLibs/arm64-v8a/libcaius_blood.so
(cd android && gradle assembleDebug)   # app/build/outputs/apk/debug/app-debug.apk
```

Blood 0.0.27 lists `android-arm64` (`aarch64-unknown-linux-android28`) as a linkable target, and the
runner's NDK supplies the toolchain. The last build produced a 382 kB APK holding a 667 kB PIE AArch64
executable (`lib/arm64-v8a/libcaius_blood.so`, sha256 starting `3df25ebc`);
`blood/android/MainActivity.java` starts it, waits for its loopback port and shows the page in a
WebView. No Caius decision is made in Java, and the APK is debug-signed and arm64-only — for sideloading,
not for Play.

Because a runner has no phone, and an Android binary needs bionic's loader, the same sources are also
built for `linux-arm64` and **executed** under QEMU: the policy refusing `file:` and a public page that
reaches into the network, and the shell binding its port, answering a `ClientMsg`, serving an artifact
with its policy and rendering the phone page. Ten checks, all passing (`fail=0`). Linking an arm64
glibc target needed the cross `-dev` packages, and nothing else: the compiler wrapper Blood suggests
was what failed, with Clang invoked without input files. That step is advisory, so a linker problem in
the cross sysroot cannot hide a green APK build.

### What the last run measured

Median of 11 interleaved runs on `ubuntu-24.04` (GitHub-hosted runner), same machine, same mock
model server, each row one whole command as a user starts it:

| workload | Caius (Rust) | Caius (Blood) | Blood / Rust |
| --- | --- | --- | --- |
| start-up (`--version`) | 2.2 ms | 1.0 ms | 0.45x |
| one reply (`-p "Say hello." --chat`) | 45.5 ms | 3.1 ms | 0.07x |
| peak RSS while replying | 12.6 MB | 2.6 MB | 0.21x |

Read that with the caveat the report itself prints: the two programs do not do identical work behind
the same command. The Rust build serves `-p` through its background daemon (`caiusd`) and records the
session, messages and usage in SQLite; this port answers in-process and keeps its state in one JSON
file under `CAIUS_HOME`. The numbers compare the two programs as they run, not two identical cache
states — which is also why the Blood reply is not "faster than the network": the Rust row pays for a
durable daemon round-trip and database writes that this port does not implement yet.

---

## Notes for reviewers

Blood is pre-alpha: the compiler moves fast and the port is written against the 0.0.27 standard
library. The uncertain corners are called out in the code where they matter (JSON string ownership,
linear file descriptors, capability plumbing), and the `check` job is the source of truth — if the
language changed under the port, that job fails first and with the compiler's own sentence.
