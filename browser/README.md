# New features for Caius

Kept apart from the app. To add them to Caius, give an agent this folder and [INTEGRATION.md](INTEGRATION.md).

| Feature | Where | In short |
|---|---|---|
| Project map | `crates/caius-map` | The whole project as one small map. The AI reads it first, you see it as a diagram. |
| Automatic handoff | `crates/caius-handoff` | Writes `HANDOFF.md` before a limit ends the run. Needs no model, so it also works when the plan is used up. |
| Browser | `crates/caius-browse`, `apps/caius-browser` | A page engine in Rust. Mark any part of a page and ask about it. The AI can open, read, click and check pages. 2.6 to 4 times less memory than Chrome. |
| Memory page | `apps/caius-lab/src/memory.rs` | Everything Caius remembers, as sentences you can change where they stand. |
| Preview | `apps/caius-lab` | All of it as Leptos pages in WebAssembly, on the same crates. |

## Try it

```bash
cargo test                          # needs no key and no network
cargo run --release -p caius-browser -- http://localhost:5173   # a window
cargo run --release -p caius-browser -- map --folder ~/my-project
cargo run --release -p caius-browser -- review http://localhost:5173
cargo run --release -p caius-browser -- shot https://news.ycombinator.com -o page.png
```

You need Rust 1.96 or newer and a C compiler. On Linux the window needs X11 or Wayland; `shot`, `read`, `review` and `mcp` need neither.

## Project map

Reads the source, not a model's guess: an import makes a solid line, a name that only one file declares makes a dashed one, and a package can only use what its manifest names. Rust, TypeScript, JavaScript, Python, Go, Java, Kotlin, C#, Swift, C, C++, Ruby, PHP and more.

| Project | Every file | The map | First map |
|---|---|---|---|
| Caius (256 files) | 515,919 tokens | about 3,900 | 65 ms |
| fast-anything (948 files) | 2,788,225 tokens | about 3,900 | 409 ms |

Tokens are estimated as bytes divided by four, like in the Caius engine. Only changed files are parsed again.

`map` writes `.caius/map.md` for the AI and `.caius/map.svg` for you.

## Automatic handoff

`Watch` follows five limits: context, model calls, time, cost, and what the provider says is left of the plan. It learns how much a step costs and writes the file when the next step may not fit, or at 90% at the latest. `Ledger` records requests, plan, files, commands with their exit codes, decisions and failures. A result that is older than the last change is marked as old. Keys and passwords are removed.

## Browser

HTML by html5ever, CSS by Stylo (the style engine of Firefox), layout by Taffy and Parley through Blitz, painting by Vello CPU, scripts by Boa. All Rust.

**Mark:** press Mark or Ctrl+M, click a thing or draw a box, type the question. The model gets the picture, the selector, the styles, the HTML and measured facts such as the contrast.

**Safety**

- Every request and every redirect is checked. A public page cannot reach your router, your local servers or your files, also not through a name that points there.
- The AI has to ask before it opens an address on your computer or in your network, except those you allow.
- Scripts run only for pages on your own computer. Other sites need your permission.
- No just-in-time compiler: scripts are interpreted.
- No tracking hosts, no third-party cookies, cookies in memory only, https first.
- Text from pages is fenced off as data in every message to the model.

**What it cannot do**

- It is not a full replacement for Chrome. Blitz is still in beta. Video, WebGL, canvas, WebAssembly, web workers, extensions and logins that need a modern script engine do not work.
- Scripts are much slower than in Chrome. Large web apps can be slow or break.
- There is no process of its own for each site, as Chrome has. Run it as its own process, which `caius-browser mcp` does. It has had no security audit.

**Speed and memory**

| | Caius, scripts off | Chrome |
|---|---|---|
| Hacker News | **63 ms, 50 MB** | 1142 ms, 432 MB |
| Wikipedia | **386 ms, 131 MB** | 1930 ms, 531 MB |

- Pictures load only when they scroll near the view, and only one size of each, so a long article does not wait for every picture in it.
- 2.6 to 4.1 times less memory than Chrome on every page tried.
- 2.6 to 5.5 times faster than Chrome on Hacker News and Wikipedia. On Wikipedia **with scripts on** Chrome is faster (991 ms against 1883 ms), because Boa interprets scripts and V8 compiles them.
- The released program is 30.8 MB and is built with link time optimisation.

Full table, method and limits: [BENCHMARK.md](BENCHMARK.md). Where the parts come from: [THIRD_PARTY.md](THIRD_PARTY.md).

## Systems

| System | State |
|---|---|
| Linux x86_64 | Built and tested. `scripts/release.sh` makes one file for glibc 2.17 or newer, which covers distributions since 2014. |
| Windows x86_64 | Built with zig. Starts and draws pages under Wine; not tried on a real Windows computer yet. |
| macOS | The code has no part that is only for Linux, but it was not built or run on a Mac yet. `ci/caius-browser.yml` is there to do that on GitHub. |

## Preview

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.131 --locked
./build-preview.sh       # writes web/, which ../src/App.tsx loads
```

A web page may only read servers that allow it, so the preview opens the sample app, Wikipedia, GitHub projects and your own HTML. The desktop program has no such limit.
