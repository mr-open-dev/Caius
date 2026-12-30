# Handoff: 2026-12-26

Requirement IDs refer to the build spec.

## 1. Goal

One local assistant with chat and code modes, usable from a terminal, a desktop window and another device.

## 2. Done and verified

Machine: Linux x86_64, kernel 6.1, 2 cores, Rust 1.100.1. **No real model was used.** All model behaviour was tested with scripted replies and mock servers.

| Command | Result |
|---|---|
| `cargo test --locked` | 94 passed, 0 failed, 2 ignored (the two measurements below) |
| `cargo clippy --locked --all-targets -- -D warnings` | clean |
| `cargo fmt --all --check` | clean |
| `cargo build --release -p caius-cli` | builds |
| `cargo xtask ui`, `cargo build -p caius-app` | builds and runs |
| `cargo deny check` | advisories, bans, licenses and sources ok |
| `cargo audit` | no known vulnerabilities; 6 indirect dependencies unmaintained |

| Target (spec 30) | Measured |
|---|---|
| Command line start under 100 ms | 4 ms for a full command with the daemon running |
| Daemon idle under 80 MB | 20 MB |
| Search 100k messages under 200 ms | 64 ms |
| Index 10k files under 30 s | 2.2 s (small generated files) |
| First token under 50 ms, LAN delay under 200 ms | not measured |

What the automated tests cover:

| Area | Checked |
|---|---|
| Providers | Streaming, tool calls, typed errors and dropped connections for all three adapters; keys do not follow redirects |
| Permissions | Command classes, chains, quoting tricks, hidden secret reads, deny over allow, untrusted folders, random input |
| Files | Read before write, changed on disk, `..` and symlink escapes, line endings, exact match |
| Commands | Exit codes, timeout, whole process tree stopped in under a second, background output |
| Sandbox | Writes outside the project blocked by the kernel, also through links and child processes |
| Undo | Git state (branch, index, stash) unchanged; full and per-file restore; warning before discarding your edits |
| Engine | Approval bound to exact arguments, plans enforced, stale evidence, limits, retries, compaction, stable prompt prefix, helper limits |
| Injection | README command, SSH key read, text that tries to close its own wrapper, memory planted by a page |
| Memory | Replacement, history, secrets refused, ranking, budget, consent |
| MCP | Stdio and HTTP round trip, changed tool definitions noticed |
| Daemon | Token, Origin and Host checks; run survives the client; replay without gaps |
| Remote | Pair, check code, single use, approve from a device, rights, revoke closes the connection |

Checked by hand:

- `caius -p`, `doctor`, `usage` and the terminal view, against a mock model server.
- The desktop app on a virtual display: a full fix-and-test task, approvals, the diff panel, both themes, and the pairing code. For a destructive command, a click and a short hold did nothing; a full hold ran it.

## 3. In progress

Nothing is half-built.

## 4. Decisions

See `DECISIONS.md`.

## 5. Known problems

- **Network blocking needs Linux 6.7+.** This machine is older, so it was never seen working. On such systems commands can use the network; only the approval step protects you. UDP is never blocked.
- **No OS sandbox on macOS or Windows.** `doctor` says so.
- **Only Linux was built.** CI is set up for macOS and Windows but has not run. Expect some fixes there.
- **The OS keychain was not tested**; this machine has none. Environment variables were.
- **Strict sandbox and shared caches:** a build that writes to a shared cache may fail until you add the folder to `sandbox.extra_write`.
- MCP servers run with your full rights, outside the sandbox.
- After an address change, a device paired with `relay = "disabled"` must pair again.
- Indirect dependencies flagged as unmaintained, with no known vulnerability: `chrono`, `paste`, `unsafe-libyaml`, `zvariant`, `zvariant_derive`, `zbus_names`.
- **Four advisories are ignored in `rust/deny.toml`, not upgraded away.** `zbus` 5.19.0 and `zvariant` 5.15.1 (reached only through the Linux keyring store) need `cargo update -p zbus -p zvariant`, and `html2text` 0.17.4 needs `cargo update -p html2text` to 0.17.5. Two of the four are defended in our own code with tests: `crates/caius-provider/src/lib.rs` drops a leading byte order mark before `eventsource-stream` can panic on one (no fixed release exists yet), and `crates/caius-tools/src/web.rs` strips terminal escapes from fetched pages. Run the updates above and delete the ignore lines.
- A tool waiting for approval is shown as "Running".

## 6. Not built

MUST items:

| ID | Missing |
|---|---|
| MCP-04 | OAuth login for remote MCP servers. Bearer tokens work. |
| MCP-02 | Version negotiation is left to the SDK; only its default version was tested |
| MCP-07 | Switches exist per server and per tool, not per project |
| PJ-02 | Skills and MCP servers are not scoped to a project (folder skills are) |
| SK-09 | Commits are recorded and reinstalling turns the skill off, but no diff is shown |
| BG-03 | A second run in the same folder waits. Separate worktrees only through `/fork worktree` |
| MEM-15 | Shown per message, not marked inside the reply |
| ART-01, ART-04 | HTML and SVG previews and stored versions work. Markdown, Mermaid and code show as text; no compare or restore |
| EXP-01 | Files are listed without a reason for each |
| VER-06, 19.8 | No measurable goals; no automatic review by risk |
| SBX-01 | Only on Linux |
| REM-07, REM-11, REM-14, MOB-01..02 | No phone app, so no phone keystore or offline queue. Another computer can act as the remote. No keep-awake. |
| TOK-12, TOK-13, 28.2 | No eval suite; token savings were not measured |
| RL-01..08 | Only the `skill-creator` skill. No link fetching or repository checks |
| PRV-18, US-C02 | Attachments work in the terminal, not in the desktop app |

Completed in the 2026-12-27 CI pass:

- **LOG-05:** `docs/ERRORS.md` now documents the provider, run, and client
  error codes and their retry behavior.
- **Round 2 CLI headers:** `caius mcp add --url URL --header NAME=VALUE` now
  accepts repeated headers. Values may themselves contain `=`, duplicates and
  malformed names are rejected, and headers are refused for stdio servers.
- **BG-03:** the engine already has a per-folder writer lock; the second code
  run is intended to wait instead of writing concurrently. No new concurrent-run
  test was added, so that timing behavior remains unverified.
- **PJ-02 (folder skills only):** `.caius/skills` and `.agents/skills` are
  already discovered with project origin. MCP servers are still global; the
  project-scoped MCP part remains open.

SHOULD and MAY items: event triggers (EV), routine templates, weekly memory tidy (MEM-11), comparing forks (FRK-03), editing a summary (CTX-09), monthly budget (TOK-18), text tool protocol (PRV-08), pulling local models (PRV-18), start at login (ARC-06), support bundle (LOG-04), decision export (DEC-04), memory as an MCP server (MEM-16), rtk, Graphify, Composio, voice, notifications beyond the app, seccomp.

`docs/SPEC.md` is not in the folder. Save your copy of the spec there.

## 7. Next three steps

1. Run `caius doctor` and a small real task with the local model you want as default. This is the biggest open question.
2. Push to GitHub and fix what CI finds on macOS and Windows.
3. Add OAuth for MCP servers, then the eval suite.

## 8. Round 2: models, files, usage, MCP and Composio

Tested
- Backend (`cargo test --workspace`): 98 passed, 0 failed. New tests: MCP custom headers are sent and required (against a mock server), header values stored only as references, default-model switch keeps the config file's comments, workspace list/read masks secrets and refuses credential files.
- Desktop window (Xvfb), checked by screenshot: Models page lists a saved provider's models with "Use" buttons and a manual name field; composer shows the current model at the bottom right with "Usage: Not available" and its tooltip; MCP page shows the Composio card (off by default, labelled as an online third-party service).

Not tested in the window
- The model dropdown opening and switching (the click missed the button; the code path is the same as `caius provider` and the tests pass).
- Files panel (browse, search, open, mask), Download buttons, and whether downloads land in the folder under WebKit.
- Pasting over 100 KB to create a .txt attachment (needs clipboard input).
- Composio against the live service: no key was available, so only the request shape from Composio's current docs (`https://connect.composio.dev/mcp`, `x-consumer-api-key`) was checked.

Not built
- MCP OAuth login. Bearer tokens and custom headers work.
- Claude Code, Codex and Antigravity as providers. The app only detects whether each CLI is on PATH and always reports usage as "Not available"; no official usage interface is connected, and nothing is estimated.
- Per-project MCP switches and a tool search across all servers.
- Files changed at the end of a reply lists everything the session has changed so far, not just the latest reply.
- macOS and Windows builds and downloads were not tried.

## 9. Round 3 (2026-12-27): apps, settings, phone, releases

Done: Composio apps (`crates/caius-composio`, used by the daemon, the Android app and the web page), the Plugins page, settings pages, dictation on the device, `/skill` messages, the Android app (`../../android`) and the release workflows. The separate Composio-over-MCP card and the Skills page are gone.

Checked: `cargo test` (Composio against mocks), `tests/e2e.mjs` in Chromium against `tests/composio-mock.mjs`, dictation in Chromium with a recording, and the desktop window on Linux: its QR code was decoded from a screenshot and used to pair a second Caius. The Android app was built and signed, not run.

Not checked:

- Composio with a real key. In particular: whether it accepts `caius://` and `http://127.0.0.1` as return addresses (Caius finds the result by asking, so only the automatic return depends on it), the state of a sign-in that is refused at a real app, whether read-only marks exist on every tool, and running a real tool.
- Android Keystore, the scanner, the microphone and the return from the browser on a real phone.
- Every release job on GitHub. FreeBSD, riscv64, Windows and macOS have never been built. FreeBSD and riscv64 carry the terminal version only.

## 10. Round 4 (2026-12-27): the + menu, projects, web search

Done: the + menu (a sheet on phones), the Projects page with files, instructions and chats, design systems, pictures in messages, web search through Exa, and Android's file picker and Back button. The Billing page is gone; `caius usage` still shows tokens. A paired phone may now create and change projects and design systems, but not open new folders or delete projects.

Checked: `cargo test`, `tests/e2e.mjs`, one real search through Exa, and the interface in Chromium against a real daemon with a mock model. The Android app was compiled, not run.

## 11. Round 5 (2026-12-27): real models on the web, own Composio accounts, Cowork, library, blue fire

Done, web version:

- Real runs in the page (`live.rs`): streaming, tools, approvals, stop, messages during a run. Six API formats (`caius-wire`).
- Account page: API keys, own providers, local servers, plans. Secrets are sealed with AES-256-GCM. The key comes from the visitor's cookie, so the database alone opens nothing.
- Composio with each person's own account, through its MCP server. The key form is gone from the web version.
- Cowork: steps, files, results and context in a side panel. In Chrome and Edge it can work in a real folder.
- Library and artifacts: versions, sharing by link, own storage, questions to the model from inside an artifact.
- Projects: goal, pin, memory, message box, chat or Cowork.
- Caius Link: one-tap OmniRoute, local models without CORS settings, plans through `codex`, `claude` and `agy`.
- `fire.rs`: the opening and the change of pages. Reduced motion switches it off.

Checked: `cargo test` of the new crates, `tests/e2e.mjs` in Chromium against `tests/mock.mjs`, and Caius Link on Linux with the real OmniRoute 3.8.56, from an empty folder to its page inside Caius. Against live Composio: registering a client and reaching the sign-in page.

Not checked:

- Composio after the sign-in with a real account. Connect Links, lists and tool calls follow its documentation and were tested with the mock.
- Answers of real hosted models, because no key was available.
- Signing in to a plan, and Caius Link on Windows, macOS and Android. It was built for them, not run there. It is not signed.
- Work in a real folder: the browser's folder dialog cannot be driven by the test.

Open: the desktop app and the Android app still use a Composio project key, and do not have the new Account and Library pages or Cowork.

