#!/usr/bin/env node
// Starts the caius program for this computer. The program comes from the platform package
// that npm installed next to this one (see optionalDependencies in package.json).
//
// Setup commands (they call the caius program, and ask questions first):
//   caius-code setup            add a model, guided
//   caius-code add model        the same
//   caius-code add mcp          add an MCP server (a web address or a command)
//   caius-code add skill        add a skill from a folder or a Git address
// Anything else is passed to caius unchanged.
"use strict";
const { spawnSync } = require("child_process");
const readline = require("readline");

const packages = {
  "linux-x64": "caius-code-linux-x64",
  "linux-arm64": "caius-code-linux-arm64",
  "freebsd-x64": "caius-code-freebsd-x64",
  "freebsd-arm64": "caius-code-freebsd-arm64",
  "darwin-x64": "caius-code-darwin",
  "darwin-arm64": "caius-code-darwin",
  "win32-x64": "caius-code-windows-x64",
  "win32-arm64": "caius-code-windows-arm64",
};

function findBinary() {
  const key = `${process.platform}-${process.arch}`;
  const name = packages[key];
  if (!name) {
    console.error(`caius has no build for ${key} yet. See https://github.com/mr-open-dev/Caius/releases`);
    process.exit(1);
  }
  const file = process.platform === "win32" ? "caius.exe" : "caius";
  try {
    return require.resolve(`${name}/bin/${file}`);
  } catch {
    console.error(`The ${name} package is missing. Reinstall with: npm install -g caius-code`);
    process.exit(1);
  }
}

// The reader of the questions. It is closed before caius runs, so caius can ask for a key itself.
let reader = null;

// Runs the caius program with these arguments and shows its output. Returns the exit code.
function caius(args) {
  if (reader) {
    reader.close();
    reader = null;
  }
  const run = spawnSync(findBinary(), args, { stdio: "inherit" });
  if (run.error) {
    console.error(run.error.message);
    return 1;
  }
  return run.status ?? 1;
}

// Questions. Each answer is the next line, whether typed or piped in.
let lines = null;

async function ask(question, fallback = "") {
  process.stdout.write(fallback ? `${question} [${fallback}]: ` : `${question}: `);
  const next = await lines.next();
  const answer = (next.done ? "" : String(next.value)).trim();
  return answer || fallback;
}

async function choose(question, options, fallback) {
  console.log(question);
  options.forEach((o, i) => console.log(`  ${i + 1}) ${o.label}`));
  for (;;) {
    const n = await ask("Choose a number", String(fallback));
    const o = options[Number(n) - 1];
    if (o) return o;
    console.log("Type a number from the list.");
  }
}

// caius-code setup, or caius-code add model: asks, then calls `caius provider add`.
async function addModel() {
  const kinds = [
    { label: "Local model on this computer (Ollama, LM Studio)", kind: "ollama", url: "http://127.0.0.1:11434", key: false },
    { label: "Claude (Anthropic)", kind: "anthropic", url: "https://api.anthropic.com", name: "claude", key: "ANTHROPIC_API_KEY" },
    { label: "Any OpenAI-compatible server", kind: "openai_compatible", url: "", key: "OPENAI_API_KEY" },
    { label: "OmniRoute gateway (free models from many companies)", kind: "omniroute", url: "http://127.0.0.1:20128/v1", key: "OMNIROUTE_API_KEY" },
  ];
  const pick = await choose("Which model?", kinds, 1);
  const name = await ask("Name it", pick.name || pick.kind);
  const url = await ask("Server address", pick.url);
  const model = await ask("Model name (for example: llama3.1, or claude-sonnet-4-5)");
  if (!url || !model) {
    console.log("The server address and the model name are both needed. Nothing was added.");
    return 1;
  }
  const args = ["provider", "add", name, "--kind", pick.kind, "--url", url, "--model", model];
  if (pick.key) {
    console.log("\nA key is never written to a file. Choose where caius reads it:");
    const how = await choose("Where is the key?", [
      { label: `An environment variable (set it in your shell first: export ${pick.key}=...)`, how: "env" },
      { label: "The operating system keychain (caius asks for the key now)", how: "keychain" },
    ], 1);
    if (how.how === "env") {
      args.push("--key-env", await ask("Variable name", pick.key));
    } else {
      args.push("--key");
    }
  }
  const code = caius(args);
  if (code !== 0) return code;
  console.log("\nChecking the setup:");
  return caius(["doctor"]);
}

// caius-code add mcp: a server by web address, or a command that starts it.
async function addMcp() {
  const type = await choose("What kind of MCP server?", [
    { label: "A web address (URL)", how: "url" },
    { label: "A program started on this computer (command)", how: "command" },
  ], 1);
  const name = await ask("Name it (for example: github)");
  if (!name) {
    console.log("A name is needed. Nothing was added.");
    return 1;
  }
  if (type.how === "url") {
    const url = await ask("Address (https://...)");
    if (!url) return 1;
    const token = await ask("Environment variable with its token (empty if none)");
    const args = ["mcp", "add", name, "--url", url];
    if (token) args.push("--token-env", token);
    return caius(args);
  }
  const command = await ask("Command and arguments (for example: npx -y @modelcontextprotocol/server-github)");
  if (!command) return 1;
  return caius(["mcp", "add", name, "--", ...command.split(/\s+/)]);
}

// caius-code add skill: a folder or a Git address.
async function addSkill() {
  const source = await ask("Skill folder or Git address (for example: https://github.com/owner/skill)");
  if (!source) {
    console.log("A folder or Git address is needed. Nothing was added.");
    return 1;
  }
  return caius(["skill", "add", source]);
}

async function interactive(fn) {
  reader = readline.createInterface({ input: process.stdin, terminal: false });
  lines = reader[Symbol.asyncIterator]();
  try {
    return await fn();
  } finally {
    if (reader) reader.close();
    reader = null;
  }
}

async function main() {
  const args = process.argv.slice(2);
  const [first, second] = args;
  if (first === "setup" || (first === "add" && second === "model")) return interactive(addModel);
  if (first === "add" && second === "mcp") return interactive(addMcp);
  if (first === "add" && second === "skill") return interactive(addSkill);
  return caius(args);
}

main().then((code) => process.exit(code ?? 0), (e) => {
  console.error(e && e.message ? e.message : e);
  process.exit(1);
});
