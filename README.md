# Caius

**One assistant for chat and code that runs on your own computer.** Talk to it in a desktop window or a terminal, and control it from your phone over an encrypted connection. Written in Rust. No account, no telemetry, and no online service is required.

![Caius on the desktop](docs/screenshots/desktop-ui.png)

---

## Contents

- [What is Caius?](#what-is-caius)
- [Caius and Caius Code](#caius-and-caius-code)
- [Download](#download)
- [Quick start](#quick-start)
- [Features](#features)
- [Speed and memory](#speed-and-memory)
- [Models](#models)
- [Permissions and safety](#permissions-and-safety)
- [Apps, MCP servers, skills and voice](#apps-mcp-servers-skills-and-voice)
- [Phone and remote control](#phone-and-remote-control)
- [The web version](#the-web-version)
- [Command reference](#command-reference)
- [Where your data lives](#where-your-data-lives)
- [Project layout](#project-layout)
- [License](#license)
- [Star history](#star-history)

---

## What is Caius?

Caius is a personal assistant that does the work on your own machine. You ask for something in plain words, such as "fix the failing build" or "summarise this folder", and it reads your files, runs commands and answers in the same place.

- **Chat and code.** Use it for ordinary conversation, or switch to code mode in a folder and let it edit files and run commands there.
- **It keeps working when you close the window.** A background service, `caiusd`, does the work, so a task keeps going if you close the desktop app or the terminal.
- **Any model.** Local models (Ollama, LM Studio), any OpenAI-compatible server, Anthropic, or the built-in OmniRoute gateway preset.
- **It asks before it does damage.** Every risky action shows the exact command or diff first, and changes can be undone.
- **Memory you can see.** What Caius remembers is stored in plain files that you can read, edit and delete.
- **Connected apps, MCP servers, skills and routines.** Add tools from Composio (Gmail, GitHub, Slack and many more), from any MCP server, or from skills you install with `npx`.
- **Control it from anywhere you have it.** Pair your phone or another computer with a QR code and a six-digit check.

---

## Caius and Caius Code

**Caius** is the whole product. It has four ways to use it:

| Way | What it is |
|---|---|
| **Desktop app** (`caius-app`) | A window for Windows, Linux and macOS, built with Tauri. Chat, projects, settings and approvals in one place. |
| **Terminal** (`caius`) | The command-line program. It can chat, work in a folder, print one answer and exit, or run as a full-screen terminal view. |
| **Phone** | An Android app (**Caius on the phone**) and a remote-control app that shows your computer's Caius on your phone. |
| **Web version** | The same interface running in a normal web page, with a server that Next.js hosts. |

**Caius Code** is the npm package for the terminal program. It is named `caius-code` on npm, and it installs the `caius` command for you:

```bash
npm install -g caius-code
caius
```

`caius-code` contains no extra logic. It picks the right prebuilt program for your system (Linux x64 or arm64, Windows x64 or arm64) and runs it. The npm packages are built from the same release files as the downloads below.

---

## Download

Every release is at [github.com/mr-open-dev/Caius/releases](https://github.com/mr-open-dev/Caius/releases). Version **v0.1.0** includes:

| You want | Get this file |
|---|---|
| Desktop app on Windows (installer) | `windows-x64.msi` or `windows-arm64.msi` |
| Desktop app on Windows (no install) | `windows-x64-portable.zip` or `windows-arm64-portable.zip` |
| Desktop app on Linux | `linux-x86_64.AppImage`, `linux-aarch64.AppImage`, `linux-x86_64.flatpak`, `.deb`, `.rpm`, `.pkg.tar.zst` |
| Terminal on Linux | `linux-x86_64.tar.gz`, `linux-aarch64.tar.gz`, `linux-riscv64.tar.gz` |
| Terminal on Windows | the portable `.zip` for your processor |
| Terminal with npm | `npm install -g caius-code` |
| Phone (Android) | `universal-signed.apk` (all phones), or `aarch64-signed.apk`, `armv7-signed.apk`, `x86_64-signed.apk` |
| Web version | `web.zip` |

Each release also has the checksums (`SHA256SUMS.txt`) and their signature. Check a download like this:

```bash
gpg --import release-signing-key.asc
gpg --verify SHA256SUMS.txt.asc
sha256sum -c SHA256SUMS.txt --ignore-missing
```

Windows files are not signed yet, so SmartScreen may warn when you open them.

**macOS is not in v0.1.0.** It will come with a later release.

---

## Quick start

1. **Install** the desktop app or run `npm install -g caius-code`.
2. **Connect a model.** Either run a local model, or add a key to a hosted one. Keys are read from an environment variable or the OS keychain, never written to a file.
   ```bash
   caius provider add local --kind ollama --url http://127.0.0.1:11434 --model <model name>
   caius provider add claude --kind anthropic --url https://api.anthropic.com --model <model name> --key-env ANTHROPIC_API_KEY
   ```
3. **Check everything:** `caius doctor`
4. **Start.** Run `caius` in a project folder for code work, or `caius --chat` to talk only.

---

## Features

### The logo reveal

When Caius opens, the flame is drawn in fire first and then settles into the logo. [Watch the full clip (MP4)](docs/screenshots/logo-reveal.mp4).

![The logo reveal](docs/screenshots/logo-reveal.gif)

### Chat

- Under your messages: copy. Under Caius's replies: copy, speak, thumbs up or down, and regenerate.
- Send a picture or a text file with the **+** button. Pictures are made smaller first, which also removes hidden data such as where a photo was taken. Text files up to 512 KB.
- Bring back something Caius made earlier with **Your artifacts**.
- Plan only mode shows what Caius intends to do before it does it.

### Code

- Work in any folder. A new chat in a project with a folder works in that folder.
- Caius reads your code, edits files and runs commands with the permissions you choose.
- Use `/skillname` in a message to load a skill.
- Every change can be undone.

### Projects

- A project groups chats, its own instructions and its own files.
- The project's instructions apply from the next message, and its files are searched for each one.
- Deleting a project deletes its chats.

### Design systems

A design system is a set of rules for colours, fonts and tone. Caius follows it whenever it designs something in that chat.

### Web search

Searches go to [Exa](https://exa.ai/docs/get-started/exa-mcp), which needs no key and has a daily limit. You can point Caius at your own SearXNG server instead, in `config.toml`:

```toml
[search]
searxng_url = "https://search.example.org"
```

Each search shows its words and asks first, unless full access is on.

---

## Speed and memory

Caius is 2 to 4.2 times faster than Claude Code and uses 68% to 93% less memory than Claude Code. These numbers come from GitHub Actions, measured with [fast-anything](https://github.com/EL4CTEO/fast-anything) on the same workload. Run `2026-12-29`, medians:

| | Caius | Claude Code / Claude Desktop |
|---|---:|---:|
| CLI start-up | **1.8 ms** | 7.5 ms |
| CLI reply, first time | **51 ms** | 103 ms |
| CLI reply, next times | **45 ms** | not measured |
| CLI memory (client) | **23 MB** | 140 MB (Claude Code) |
| Desktop window shown | **106 ms** | 318 ms |
| Desktop memory settles | **3.1 s** | 4.5 s |
| Desktop memory, all processes | **94 MB** (65 MB shared-adjusted) | 1,396 MB (660 MB shared-adjusted) |

The CLI reply test uses a mock model server, so it measures the tools themselves, not model speed. Desktop reply time is not measured. Every result, the method and the versions are in the **benchmark-report** artifact of the [Speed workflow](https://github.com/mr-open-dev/Caius/actions/workflows/speed.yml).

---

## Models

| Kind | Examples | How |
|---|---|---|
| Local | Ollama, LM Studio | `--kind ollama` with the server address |
| Hosted | Anthropic | `--kind anthropic` with a key |
| OpenAI-compatible | Any server with that API | a URL, a model and a key |
| OmniRoute gateway | Free models from many companies behind one address | the built-in preset |

Caius speaks six model APIs: OpenAI Chat Completions and Responses, Anthropic, Azure OpenAI (both), and Gemini.

**OmniRoute.** The desktop **Models → OmniRoute** card starts with `http://127.0.0.1:20128/v1` and the model `auto`. Saving it makes it the default. OmniRoute is not bundled or started by Caius, and connecting it does not connect any upstream account. OmniRoute may forward chats and provider keys to the services it routes to.

**Context size.** Set `context_window` for a provider in `config.toml` if the model has room. Code mode needs at least 16,384 tokens.

---

## Permissions and safety

Caius has three permission levels, so you decide how much it can do on its own:

| Level | What happens |
|---|---|
| `ask` (start) | Reading in the project is free. Everything else asks. |
| `auto` | Project edits run. Builds and tests run too, once you trust the folder with `caius trust .` |
| `full` | Everything runs. Needs you to type `I understand` and ends with the session. |

At `ask` and `auto`, anything destructive, sent outside, or secret always asks. You can add your own rules in the config file. A project can only add stricter ones:

```toml
[[permissions.rules]]
effect = "allow"              # allow | ask | deny
tool = "run_command"
match = "cargo test*"
```

**Sandbox.** On Linux, Landlock limits what commands can write to your project and a temp folder. If a build needs a shared cache, add it:

```toml
[sandbox]
extra_write = ["/home/you/.cargo"]
```

On macOS and Windows there is no OS sandbox yet. `caius doctor` shows what is active.

**Keys.** Provider keys and app sign-ins are stored encrypted or in the OS keychain. On the web version they are encrypted with a key made from a cookie of your browser.

---

## Apps, MCP servers, skills and voice

**Apps** (Gmail, GitHub, Slack and many more) connect through [Composio](https://composio.dev). Requests and the data in them pass through Composio's servers. For each app, you choose what Caius may do: reading is allowed, sending and changing asks, and deleting asks.

**MCP servers** work without Composio. Add one in the app with **Create → Add MCP via URL**, or with **Import MCP from JSON** (the `mcpServers` format). New servers start switched off, and enabling one accepts its current tool list.

**Skills.** Ask Caius to install a skill, for example with `npx skills add owner/name`. Then write `/name` in a message. Caius looks in `~/.agents/skills`, `~/.claude/skills`, and the same folders in your project. Naming a skill loads its instructions. Its commands still ask for permission.

**Voice.** The microphone button turns speech into text with Whisper, on your device. The model is downloaded from Hugging Face once.

---

## Phone and remote control

Caius on your phone is the screen. Your computer does the work.

1. On the computer, open **Settings → Capabilities → Remote control → Show a QR code** (or run `caius device pair`).
2. On the phone, open Caius and press **Scan the QR code**. Compare the six digits, then confirm on the computer.

The connection is encrypted and goes directly between your devices, through iroh's relays only to find each other. The relays cannot read the traffic. You can turn relays off with `relay = "disabled"` under `[remote]` for direct connections only.

Your phone's identity and your app key are encrypted with a key that Android Keystore makes and never gives out. The phone needs Android 8 or newer.

From the terminal, pair with `caius remote pair <code> --name pc`, then run `caius --remote pc`.

---

## The web version

The same interface runs in a normal web page as WebAssembly. Each visitor connects their own model, through an API key, a model on their computer, or [Caius Link](rust/apps/caius-link). Without a model, replies are samples and say so.

Caius Link is a small program on the visitor's computer. It sets up OmniRoute, reaches local models, and uses plans through each maker's official program.

Setup for the server is in [`packaging/WEB.md`](packaging/WEB.md).

---

## Command reference

```bash
caius                               # work in this folder
caius "fix the failing build"       # start with a request
caius --chat                        # talk only
caius -p "summarise README.md"      # print one answer and exit (never waits for approval)
caius -p --output json "..."        # the same, as JSON
caius --continue                    # resume the last chat
caius --help                        # everything else, and the exit codes
```

In the terminal view, `/help` lists the commands. Every command below also works there with a slash, for example `/provider add ...`, `/mcp add --url URL`, `/skill ...` or `/doctor`.

| Command | What it does |
|---|---|
| `caius provider add ...` | Add a model |
| `caius provider omniroute` | Add the OmniRoute preset |
| `caius doctor` | Check the install, the sandbox and the model |
| `caius trust <folder>` | Trust a folder for `auto` builds and tests |
| `caius mcp add ...` | Add an MCP server (`--url` and `--header` for web servers) |
| `caius device pair` | Show a code to pair a phone or another computer |
| `caius remote pair <code>` | Pair this computer with another |
| `caius stop` | Stop the background service (after changing its environment variables) |
| `caius export <folder>` | Save everything as JSON and Markdown |

---

## Where your data lives

On Linux:

| What | Where |
|---|---|
| Config | `~/.config/caius/config.toml` |
| Data | `~/.local/share/caius/` |
| Logs | `~/.local/state/caius/` |

Set `CAIUS_HOME` to move all of it into one folder.

---

## Project layout

| Folder | What it holds |
|---|---|
| [`rust/`](rust/README.md) | The core: the `caius` terminal program, the `caiusd` background service, the desktop app (`apps/caius-app`), the shared interface (`apps/caius-ui`), and about twenty library crates |
| [`blood/`](blood/README.md) | The same terminal program, background service and web console, written again in [Blood](https://github.com/anomalyco/blood), with a workflow that measures it against the Rust build |
| [`android/`](android/README.md) | The Android remote-control app |
| [`rust-android/`](rust-android) | The Caius phone app |
| `src/`, `public/` | The web version: the interface as WebAssembly, and the server that Next.js hosts |
| `npm/` | The `caius-code` npm package and the script that builds it from the release files |
| `packaging/` | Installers, the asset list and the signing script |
| `scripts/` | Helper scripts |
| `.github/workflows/` | The builds and the releases |
| `docs/` | Release steps and screenshots |

For how to set up a development machine and how the folders fit together, see [`docs/SETUP.md`](docs/SETUP.md). For releases, see [`docs/RELEASING.md`](docs/RELEASING.md).

---

## License

MIT. See [LICENSE](LICENSE).

---

## Star history

[![Star History Chart](https://api.star-history.com/svg?repos=mr-open-dev/Caius&type=Date)](https://star-history.com/#mr-open-dev/Caius&Date)
