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
| Terminal output, control-code stripping | `print.rs` | `fault.blood`, `json.blood` |

Deliberate simplifications, all forced by the toolchain's current first-party stack:

- **Models over cleartext HTTP only.** `std.sys.Net` talks to IPv4 literals; there is no TLS in this
  port, so provider URLs must be `http://` (a local Ollama, OmniRoute, or the benchmark's mock
  server). Hostnames are refused with a sentence instead of being resolved.
- **State is one JSON file** (`$CAIUS_HOME/data/caius-state.json`) instead of SQLite, and providers
  are authenticated with `--key-env` environment variables instead of the OS keychain.
- **`-p` only.** The interactive full-screen view needs a terminal UI package; without one the
  program prints the answer and exits, and says so when no prompt was given.
- **No tool execution yet.** The Rust CLI runs shell tools under a sandbox with approvals; the Blood
  port records sessions, memory, decisions and usage but does not run commands.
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
| `http.blood` | HTTP/1.1 over `std.sys.Net`, URL splitting, reply parsing |
| `state.blood` | `CAIUS_HOME` paths, JSON state, item helpers, run log |
| `json.blood` | JSON string builders and `std.json.Doc` readers |
| `fault.blood` | `Fault`, terminal output, control-code stripping, file helpers |
| `web.blood` | The web console (`caius.web.main`) |
| `desktop.blood` | The desktop shell (`caius.desktop.main`): routes, artifact policy, link check |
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
type, an unknown artifact as `404`, `https` links allowed and `http:`/`file:` links refused. The same
checks exist as unit tests on `caius.desktop.response_for`, which needs no socket.

This is **not** a replacement for the window measurement. `speed.yml` builds the real `caius-app` and
times it on a virtual screen with `scripts/bench/desktop.py` (window shown, settled memory, idle
memory); the Blood port has no window to put in front of `xdotool`, so no desktop timing is claimed
for it here.

### What the last run measured

Median of 11 interleaved runs on `ubuntu-24.04` (GitHub-hosted runner), same machine, same mock
model server, each row one whole command as a user starts it:

| workload | Caius (Rust) | Caius (Blood) | Blood / Rust |
| --- | --- | --- | --- |
| start-up (`--version`) | 1.6 ms | 0.7 ms | 0.44x |
| one reply (`-p "Say hello." --chat`) | 43.4 ms | 1.9 ms | 0.04x |
| peak RSS while replying | 13.2 MB | 2.5 MB | 0.19x |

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
