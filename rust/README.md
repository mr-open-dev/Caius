# Caius

One assistant for chat and code that runs on your own computer. Written in Rust. No account, no telemetry, no required online service.

- **Chat and code** in the terminal or a desktop window. A background service does the work, so closing the window never stops a task.
- **Any model**: Ollama, any OpenAI-compatible URL, Anthropic, or a built-in OmniRoute gateway preset.
- **Asks before damage**: every risky action shows the exact command or diff first. Changes can be undone.
- **Proof before "done"**: test and build results come from the real commands, not from the model's words.
- **Memory you can see**, edit and delete.
- **Connected apps, MCP servers, skills, routines**, and control from your phone or another computer over an encrypted connection.

What works, what does not, and what was tested: [docs/HANDOFF.md](docs/HANDOFF.md).

## Build

You need Rust 1.95 or newer, a C compiler and Git.

```bash
cd rust
source setup.sh          # only if you have no Rust (Linux x86_64)
cargo build --release    # makes target/release/caius
cargo test               # needs no model, key or network
```

Put `target/release/caius` somewhere on your `PATH`.

### Desktop app

```bash
# Debian/Ubuntu
sudo apt install libwebkit2gtk-4.1-dev librsvg2-dev libayatana-appindicator3-dev libxdo-dev
rustup target add wasm32-unknown-unknown   # conda: install rust-std-wasm32-unknown-unknown
cargo xtask ui                             # builds the interface
cargo build --release -p caius-app         # makes target/release/caius-app
```

### Web version

```bash
cargo xtask ui ../public/caius             # the interface
cargo xtask server ../src/server           # the server, which Next.js loads
../scripts/build-link.sh                   # Caius Link for every system (needs zig and cargo-zigbuild)
```

The same interface runs in a normal page as WebAssembly. An engine inside the page (`apps/caius-ui/src/engine.rs`) speaks the daemon's protocol, and `live.rs` runs real models with tools, approvals and artifacts. Without a connected model, replies are samples and say so.

| Crate | Job |
|---|---|
| `apps/caius-server` | Sign-ins, encrypted secrets, model requests and Composio for the web version. Runs in Node as WebAssembly |
| `apps/caius-link` | A small program on the visitor's computer: sets up OmniRoute, reaches local models, and uses plans through the makers' official programs |
| `crates/caius-wire` | Six model APIs: OpenAI Chat Completions and Responses, Anthropic, Azure OpenAI (both), Gemini |
| `crates/caius-composio` (`byoa`) | Signing in to one's own Composio account, Connect Links, and what each tool may do |

macOS needs the Xcode command line tools, Windows needs WebView2. Neither has been tried yet.

## First run

```bash
# A local model, free
caius provider add local --kind ollama --url http://127.0.0.1:11434 --model <model name>

# Or a hosted one. The key stays in an environment variable or the OS keychain, never in a file.
caius provider add claude --kind anthropic --url https://api.anthropic.com --model <model name> --key-env ANTHROPIC_API_KEY

# Or use the built-in OmniRoute preset (start OmniRoute and create its key first).
caius provider omniroute --key-env OMNIROUTE_API_KEY

caius doctor             # checks everything, including the model
```

The background service reads environment variables when it starts. After setting a new one, run `caius stop`.

The desktop **Models → OmniRoute** card starts with `http://127.0.0.1:20128/v1` and model `auto`; saving it writes the provider preset and makes it the default. Existing configurations are not changed until you choose to save it. OmniRoute itself is not bundled or started by Caius, and connecting it does not connect any upstream provider accounts. OmniRoute may forward chats and provider credentials to the upstream services it routes to.

### Plugins: apps and MCP servers

**Apps** (Gmail, GitHub, Slack and many more) connect through [Composio](https://composio.dev). Requests to apps, and the data in them, pass through Composio's servers.

*Web version: everyone uses their own account, and there is no key to copy.* The first time someone adds an app, Composio's sign-in opens in a small window. Caius registers itself there as a client (OAuth 2.1 with PKCE, RFC 7591), receives tokens for that person only, and stores them encrypted. The window then goes on to the Connect Link of the app and closes when Composio reports it as connected. Every search and every tool call of a chat goes to `connect.composio.dev/mcp` with that person's token and uses their quota. For each app you choose what Caius may do: read (allowed), send and change (asks), delete (asks).

*Desktop and phone:* these still use a project API key that you enter yourself, kept in the OS keychain or Android Keystore.

**MCP servers** work without Composio: **Create → Add MCP via URL** or **Import MCP from JSON** (the `mcpServers` format). They start switched off; enabling one accepts its current tool definitions. Keys in `env` and `headers` move to the keychain.

### Projects, files and design systems

**+** in the message box holds what can go with a message:

- **Upload** takes pictures and text files up to 512 KB. Pictures are made smaller first, which also removes hidden data such as the place a photo was taken.
- **Your artifacts** sends along something Caius made in an earlier chat.
- **Add to project** puts the chat into a project. The project's instructions apply from the next message, and its files are searched for each one. A new chat in a project with a folder works in that folder. Deleting a project deletes its chats.
- **Design system** is a set of rules for colours, fonts and tone that Caius follows whenever it designs something in that chat.
- **Web search** offers or withholds the web tools.

A folder for all new chats is set under **Settings → Code**. **Plan only** is below the message box.

### Web search

Searches go to [Exa](https://exa.ai/docs/get-started/exa-mcp), which needs no key and has a daily limit. To use your own SearXNG server instead:

```toml
[search]
searxng_url = "https://search.example.org"
```

Each search shows its words and asks first, unless full access is on.

### Skills

There is no page for skills. Ask Caius to run the install command, such as `npx skills add owner/name`, then write `/name` in a message. Caius looks in `~/.agents/skills`, `~/.claude/skills`, and the same folders of the project. Naming a skill loads its text; its commands still ask for permission.

### Voice

The microphone button writes down what you say with Whisper, on your device ([Transformers.js](https://github.com/huggingface/transformers.js)). The model is downloaded from Hugging Face once. On Linux it depends on the system web view allowing the microphone.

Set `context_window` for the provider in `config.toml` if the model has room. Code mode needs at least 16384 tokens. For Ollama, Caius asks the server to run with that size.

## Use

```bash
caius                                # work in this folder
caius "fix the failing test"
caius --chat                         # talk only
caius -p "summarize README.md"       # print and exit; never waits for approval
caius -p --output json "..."
caius --continue
caius --help                         # everything else, and exit codes
```

In the terminal view, `/help` lists the commands.

### Permissions

| Level | What happens |
|---|---|
| `ask` (start) | Reading in the project is free. Everything else asks. |
| `auto` | Project edits run. Builds and tests run too, once you trust the folder with `caius trust .` |
| `full` | Everything runs. Needs the typed phrase `I understand` and ends with the session. |

At `ask` and `auto`, anything destructive, outbound or secret always asks. Your own rules go in the config file; a project can only add stricter ones:

```toml
[[permissions.rules]]
effect = "allow"              # allow | ask | deny
tool = "run_command"
match = "cargo test*"
```

On Linux, Landlock limits command writes to the project and a temp folder. If a build needs a shared cache, add it:

```toml
[sandbox]
extra_write = ["/home/you/.cargo"]
```

On macOS and Windows there is no OS sandbox yet. `caius doctor` tells you what is active.

### Control it from another computer

```bash
caius device pair                    # on the computer: shows a QR code and a text code (or Settings, Capabilities, Remote control)
caius remote pair <code> --name pc   # on the other device
caius --remote pc
```

By default iroh's public relays help devices find each other. They cannot read the traffic. Set `relay = "disabled"` under `[remote]` for direct connections only.

## Files

| What | Linux |
|---|---|
| Config | `~/.config/caius/config.toml` |
| Data | `~/.local/share/caius/` |
| Logs | `~/.local/state/caius/` |

`CAIUS_HOME` moves all of it to one folder. `caius export <folder>` saves everything as JSON and Markdown.

## License

MIT. See [LICENSE](../LICENSE).
