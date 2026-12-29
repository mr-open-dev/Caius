# Adding this to Caius

For the agent (or person) who does it. Paths starting with `rust/` are in the Caius repository, checked at commit `6d88247`. Do the steps in this order; each one works without the next.

## 0. Without touching the code

The browser, the map and the handoff reader are also an MCP server, and Caius can already use those:

```bash
cargo build --release -p caius-browser     # in this folder
caius mcp add browser -- /path/to/caius-browser mcp --folder /path/to/project --allow localhost:5173
```

New servers start switched off, so enable it under Plugins. `--allow` names the addresses on this computer that the AI may open without asking.

## 1. Project map and automatic handoff

```bash
cp -r newfeutures/crates/caius-map newfeutures/crates/caius-handoff rust/crates/
git apply newfeutures/integration/caius-engine.patch
cd rust && cargo test -p caius-agent
```

What the patch does:

| File | Change |
|---|---|
| `rust/Cargo.toml`, `crates/caius-agent/Cargo.toml` | The two crates as dependencies |
| `caius-agent/src/lib.rs` | `Live` gets a `mapper` next to `index` |
| `caius-agent/src/prompt.rs` | The repository map in the prompt comes from `caius-map`. It has parts, a diagram and the files that fit the request, and covers more languages. `tokens.repo_map_tokens` still sets its size; 4000 shows everything. |
| `caius-agent/src/auto_handoff.rs` | New. Reads the stored messages into a `Ledger` and writes `HANDOFF.md` and `.caius/map.md` |
| `caius-agent/src/run.rs` | When a run ends at a limit, or the provider says the plan is used up, the handoff is written before the run is closed |
| `caius-agent/src/tests.rs` | Two tests for it |

With the patch all 28 tests of `caius-agent` pass: the 26 that were there and the 2 new ones. Commit the changed `Cargo.lock`, because CI builds with `--locked`.

The existing `find_symbol` tool keeps using `caius-index`. `/handoff` stays as it is: it asks the model and starts a new session.

Still to do for the full feature:

1. **Before the limit, not only at it.** Keep one `caius_handoff::Watch` per session. In `agent_loop`, after `ServerEvent::ContextMeter` is emitted, call `watch.observe(Limit::Context, used, available)`, and the same for `Limit::Calls`, `Limit::Time` and `Limit::Cost` where those limits are checked. On `Signal::Write` call `self.auto_handoff(&why, &[])` and go on. On `Signal::Prepare` add a line to the next message: finish the current step and start nothing large.
2. **Plan limits.** Pass the answer headers of the provider to `watch.headers(...)`. `caius-provider` drops them today.
3. **Starting from a handoff.** When a session opens in a folder with `HANDOFF.md`, offer "Go on from the handoff" and put `caius_handoff::resume(root)` in front of the first message.
4. **Other tools.** Write `caius_handoff::POINTER` into `AGENTS.md` or `CLAUDE.md`, so that Claude Code or Codex find both files.
5. **Tools.** Add `map_project` and `map_look` as built-in tools next to `find_symbol`. `apps/caius-browser/src/mcp.rs` shows both in a few lines. Risk: read.

## 2. Memory page

Copy `apps/caius-lab/src/memory.rs` to `rust/apps/caius-ui/src/memory.rs`, without `Sample`. Append `apps/caius-lab/features.css` to `rust/apps/caius-ui/style.css`. **Do not copy `base.css`**: it is a copy of colours the app already has.

In `main.rs`, show it for `Page::Memory` instead of `pages::Data`. It takes rows and gives back actions:

| `Act` | Message |
|---|---|
| `Add { subject, fact, project }` | `MemoryAdd { subject, fact, project: project.then(...) }` with the id of the open project |
| `Edit { id, fact }` | `MemoryEdit { id, fact }` |
| `Pin { id, pinned }` | `MemoryPin { id, pinned }` |
| `Forget { id }` | `MemoryForget { id }`, sent when the "Forgotten" note closes, so that Undo needs no server |
| `Restore { row }` | Nothing to send if the message above was held back |

After each action load `MemoryList { project, history: false }` again. Icons: replace `crate::icons::Icon` with the one of the app and add the paths for `pin` and `bin`. `engine.rs` calls the origin `user_stated` and `caius-memory` calls it `user_said`; the page understands both.

## 3. Browser panel

Copy `crates/caius-browse` to `rust/crates/` and `apps/caius-browser` to `rust/apps/`, and add their lines from `Cargo.toml` here to `[workspace.dependencies]`. **Keep the exact versions of Blitz and Boa.** `rust/deny.toml` already allows the licence of Stylo.

- **One thread per browser.** `Browser` holds a script engine that cannot move between threads. Start a thread in `caiusd`, create the `Browser` there and talk to it through a channel.
- **Messages.** Add to `ClientMsg`: open, back, reload, mouse, wheel, key, resize, mark (a point or an area), ask. Add a `ServerEvent` with a picture (PNG from `Frame::png`), title, address and notes. New messages need the `admin` right until someone decides otherwise, which is what `Scope` already does.
- **Panel.** `apps/caius-lab/src/browser.rs` is the interface. Replace the `with(|p| ...)` calls, which reach the engine in the same page, with those messages.
- **Marks.** Send `Mark::message(question)` as text and `Page::picture_of(&mark).png()` as picture of the next user message. The function already fences off the words of the page.
- **Tools.** `Browser::tools()` lists names, descriptions, arguments and `Reach`. Map `Read` to the read risk, `Outbound` to outbound, `Act` to a risk that asks. If a `Reply` has `ask`, show it as an approval, and after a yes run the same tool with `call_allowed`. The model has no argument with which it could allow itself something; keep it that way.
- **Sandbox.** A process of its own is safer than a thread. Starting `caius-browser mcp` through `caius-sandbox` gives both.

## 4. Map page

`apps/caius-lab/src/map.rs` draws a `caius_map::ProjectMap`. Let the daemon build it with `read_folder` and `Mapper::update` and send it as JSON; `ProjectMap` has `Serialize` and `Deserialize`. In the interface use the crate with `default-features = false`.

## Systems

`ci/caius-browser.yml` builds for Linux, Windows and macOS on GitHub and starts each program once. Copy it to `.github/workflows/`. `scripts/release.sh` makes the Linux files for glibc 2.17 with zig, like `scripts/build-link.sh` does for Caius Link.

What was checked, all on one Linux computer:

- **Linux x86_64:** all tests, the window on a virtual screen, and the MCP server with the official client. The file made for glibc 2.17 asks for nothing newer and draws pages.
- **Windows x86_64:** built with zig. Under Wine it starts and draws a page. Wine 8 lacks `bcryptprimitives.dll`, which Windows has, so a stand-in was used. The window was not tried, and neither was a real Windows computer.
- **macOS:** not built and not run.
- The workflow in `ci/` was written but has not run yet.

## Before you say it is done

- `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --all --check`, `cargo deny check`
- `cargo xtask ui` and one look at the memory page in light, dark and on a narrow window
- A run that hits `limits.model_calls` leaves a `HANDOFF.md`
- Update `rust/docs/HANDOFF.md` and `rust/docs/THIRD_PARTY.md` (use `THIRD_PARTY.md` here)
