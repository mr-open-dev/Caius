# caius-code

One assistant for chat and code, on your own computer. This package installs the `caius` command.

```bash
npm install -g caius-code
caius              # work in this folder
caius --chat       # talk only
caius --help
```

Inside the chat, type `/help` for the commands. `/connect` shows how to add a model. Every command of the `caius` program also works with a slash, for example `/provider add ...`, `/mcp add --url URL` or `/doctor`.

## Set it up

Guided, with questions:

```bash
caius-code setup           # add a model (local, Claude, any OpenAI-compatible server, or OmniRoute)
caius-code add model       # the same
caius-code add mcp         # add an MCP server: a web address, or a command that starts it
caius-code add skill       # add a skill from a folder or a Git address
```

Or in one line, with the same program:

```bash
caius provider add local --kind ollama --url http://127.0.0.1:11434 --model MODEL
caius provider add claude --kind anthropic --url https://api.anthropic.com --model MODEL --key-env ANTHROPIC_API_KEY
caius mcp add github --url https://example.com/mcp --token-env GITHUB_TOKEN
caius skill add https://github.com/owner/skill
caius doctor
```

Keys are read from an environment variable or the OS keychain. They are never written to a file.

## Which systems

The right program is installed for your system, from these packages:

- Linux x64 and arm64 (includes Ubuntu under proot on Android)
- Windows x64 and arm64

macOS and FreeBSD are not in this release yet.

## More

- Source, documentation and releases: https://github.com/mr-open-dev/Caius
- License: MIT
