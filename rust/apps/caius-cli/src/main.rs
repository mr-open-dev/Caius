//! `caius`: terminal interface and command line client.
#![forbid(unsafe_code)]

mod fire;
mod print;
mod tui;

use anyhow::{Context, Result, bail};
use caius_client::{self as client, Client};
use caius_config::Paths;
use caius_protocol::{ClientMsg as M, Scope, ServerMsg};
use caius_types::Mode;
use clap::{Args, Parser, Subcommand};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;

const EXIT: &str = "Exit codes:\n  0  done\n  1  error\n  2  wrong usage\n  3  finished, but some actions were refused because nobody could approve them (-p)\n  4  stopped at a limit\n  5  interrupted";

#[derive(Parser)]
#[command(name = "caius", version, about = "One assistant for chat and code, on your own computer.", after_help = EXIT, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
    #[command(flatten)]
    start: Start,
}

#[derive(Args)]
struct Start {
    /// Start with this prompt
    prompt: Option<String>,
    /// Print the answer and exit. Never waits for approval.
    #[arg(short, long)]
    print: bool,
    /// Output format for --print
    #[arg(long, value_parser = ["text", "json"], default_value = "text")]
    output: String,
    /// Continue the last session
    #[arg(long = "continue")]
    cont: bool,
    /// Open a session by id
    #[arg(long, value_name = "ID")]
    resume: Option<String>,
    /// Conversation only; no access to this folder
    #[arg(long)]
    chat: bool,
    /// Do not read or write memory
    #[arg(long)]
    incognito: bool,
    /// Folder to work in
    #[arg(short = 'C', long, value_name = "DIR")]
    cwd: Option<PathBuf>,
    /// Use a project by name or id (its instructions, files and memory)
    #[arg(long, value_name = "NAME")]
    project: Option<String>,
    /// Provider for this session
    #[arg(long, requires = "model")]
    provider: Option<String>,
    /// Model for this session
    #[arg(long, requires = "provider")]
    model: Option<String>,
    /// Drive a paired computer instead of this one
    #[arg(long, value_name = "NAME")]
    remote: Option<String>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the daemon in the foreground
    Serve,
    /// Stop the daemon
    Stop,
    /// Check the setup
    Doctor,
    /// Model providers
    #[command(subcommand)]
    Provider(ProviderCmd),
    /// MCP servers
    #[command(subcommand)]
    Mcp(McpCmd),
    /// Skills
    #[command(subcommand)]
    Skill(SkillCmd),
    /// What Caius remembers
    #[command(subcommand)]
    Memory(MemoryCmd),
    /// Recorded choices
    #[command(subcommand)]
    Decision(DecisionCmd),
    /// Projects with instructions and files
    #[command(subcommand)]
    Project(ProjectCmd),
    /// Devices allowed to control this computer
    #[command(subcommand)]
    Device(DeviceCmd),
    /// Use this machine as a remote control for another computer
    #[command(subcommand)]
    Remote(RemoteCmd),
    /// Scheduled tasks
    #[command(subcommand)]
    Routine(RoutineCmd),
    /// Sessions
    #[command(subcommand)]
    Session(SessionCmd),
    /// Documents Caius made
    #[command(subcommand)]
    Artifact(ArtifactCmd),
    /// Trust a folder, so `auto` may run its builds and tests
    Trust {
        path: PathBuf,
        /// Withdraw trust
        #[arg(long)]
        remove: bool,
    },
    /// Tokens and cost of the last 30 days
    Usage,
    /// Save everything as JSON and Markdown
    Export { dir: PathBuf },
}

#[derive(Subcommand)]
enum ProviderCmd {
    List,
    /// Add a provider. The key is asked for, or read from --key-env.
    Add {
        name: String,
        #[arg(long, value_parser = ["ollama", "openai_compatible", "anthropic", "omniroute"])]
        kind: String,
        #[arg(long)]
        url: String,
        #[arg(long)]
        model: String,
        /// Read the key from this environment variable every time instead of the OS keychain
        #[arg(long, value_name = "VAR")]
        key_env: Option<String>,
        /// Ask for a key and keep it in the OS keychain
        #[arg(long, conflicts_with = "key_env")]
        key: bool,
    },
    /// Configure the built-in OmniRoute gateway and make it the default.
    #[command(name = "omniroute")]
    OmniRoute {
        #[arg(long, default_value = "http://127.0.0.1:20128/v1")]
        url: String,
        #[arg(long, default_value = "auto")]
        model: String,
        /// Read the OmniRoute key from this environment variable.
        #[arg(long, value_name = "VAR")]
        key_env: Option<String>,
        /// Ask for a key and keep it in the OS keychain.
        #[arg(long, conflicts_with = "key_env")]
        key: bool,
    },
    /// Send a tiny request and show the real result
    Test {
        name: String,
        #[arg(long)]
        model: Option<String>,
    },
    Models {
        name: String,
    },
}
#[derive(Subcommand)]
enum McpCmd {
    List,
    /// caius mcp add NAME --url URL   or   caius mcp add NAME -- COMMAND ARGS
    Add {
        name: String,
        #[arg(long)]
        url: Option<String>,
        /// Environment variable with the token for --url
        #[arg(long)]
        token_env: Option<String>,
        /// Additional HTTP header as NAME=VALUE; repeat for multiple headers
        #[arg(long = "header", value_name = "NAME=VALUE")]
        headers: Vec<String>,
        #[arg(last = true)]
        command: Vec<String>,
    },
    /// Add the servers listed in this folder's .caius/mcp.toml, switched off
    Import,
    /// Approve the command and its current tools, and switch it on
    Enable {
        name: String,
    },
    Disable {
        name: String,
    },
    /// Switch one tool on or off
    Tool {
        server: String,
        tool: String,
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    Restart {
        name: String,
    },
    Remove {
        name: String,
    },
}
#[derive(Subcommand)]
enum SkillCmd {
    List,
    /// Install from a folder or Git URL
    Add {
        source: String,
    },
    Enable {
        name: String,
        /// Enable without the question. Only after reading the files yourself.
        #[arg(long)]
        yes: bool,
    },
    Disable {
        name: String,
    },
    Remove {
        name: String,
    },
}
#[derive(Subcommand)]
enum MemoryCmd {
    List {
        /// Include replaced facts
        #[arg(long)]
        history: bool,
    },
    Search {
        query: String,
    },
    Add {
        subject: String,
        fact: String,
    },
    Edit {
        id: String,
        fact: String,
    },
    Pin {
        id: String,
    },
    Unpin {
        id: String,
    },
    Forget {
        id: String,
    },
}
#[derive(Subcommand)]
enum DecisionCmd {
    List,
    Add {
        topic: String,
        choice: String,
        #[arg(long)]
        reason: String,
        #[arg(long)]
        rejected: bool,
    },
}
#[derive(Subcommand)]
enum ProjectCmd {
    List,
    Create {
        name: String,
        #[arg(long, default_value = "")]
        instructions: String,
        #[arg(long)]
        folder: Option<String>,
    },
    AddFile {
        project: String,
        file: PathBuf,
    },
    /// Shows what would be removed; add --yes to do it
    Delete {
        project: String,
        #[arg(long)]
        yes: bool,
    },
}
#[derive(Subcommand)]
enum DeviceCmd {
    /// Show a QR code and wait for a device
    Pair {
        /// Rights: view, chat, approve, run
        #[arg(long, default_value = "view,chat,approve,run", value_delimiter = ',')]
        scopes: Vec<String>,
    },
    List,
    Revoke {
        id: String,
    },
}
#[derive(Subcommand)]
enum RemoteCmd {
    /// Pair with the code shown by `caius device pair` on the other computer
    Pair {
        code: String,
        #[arg(long, default_value = "computer")]
        name: String,
        /// Name shown on the other computer
        #[arg(long, default_value = "terminal")]
        device_name: String,
    },
}
#[derive(Subcommand)]
enum RoutineCmd {
    /// Add a routine with a cron schedule, for example "0 9 * * 1"
    Add {
        name: String,
        #[arg(long)]
        cron: String,
        #[arg(long)]
        prompt: String,
        /// Tools it may use; read-only tools if left out
        #[arg(long, value_delimiter = ',')]
        tools: Vec<String>,
        /// Run once after the computer was asleep at the planned time
        #[arg(long)]
        run_missed: bool,
    },
    List,
    Enable {
        id: String,
    },
    Disable {
        id: String,
    },
    Run {
        id: String,
    },
    History {
        id: String,
    },
}
#[derive(Subcommand)]
enum ArtifactCmd {
    List {
        session: String,
    },
    /// Save the original content to a file
    Save {
        id: String,
        file: PathBuf,
    },
    /// Write a safe preview page: scripts are isolated and the network is blocked
    Preview {
        id: String,
        file: PathBuf,
    },
}
#[derive(Subcommand)]
enum SessionCmd {
    /// List sessions, or find them by words
    List {
        query: Option<String>,
    },
    Show {
        id: String,
    },
    Delete {
        id: String,
    },
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == "__sandbox") {
        std::process::exit(caius_sandbox::helper_main(args));
    }
    // `caius ... | head` closes the pipe early; that is normal, not a crash.
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        if p.payload_as_str().is_some_and(|m| m.contains("Broken pipe")) {
            std::process::exit(0);
        }
        usual(p);
    }));
    let cli = Cli::parse();
    if matches!(cli.cmd, Some(Cmd::Serve)) {
        if let Err(e) = caiusd::run() {
            eprintln!("caius: {e:#}");
            std::process::exit(1);
        }
        return;
    }
    let code = match tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build() {
        Ok(rt) => rt.block_on(async { real_main(cli).await }),
        Err(e) => Err(e.into()),
    };
    match code {
        Ok(c) => std::process::exit(c),
        Err(e) => {
            eprintln!("caius: {}", print::clean(&format!("{e:#}")));
            std::process::exit(1);
        }
    }
}

fn here() -> Result<String> {
    Ok(std::env::current_dir()?.to_string_lossy().into_owned())
}

async fn real_main(cli: Cli) -> Result<i32> {
    let paths = Paths::detect()?;
    let Some(cmd) = cli.cmd else { return start(&paths, cli.start).await };
    match &cmd {
        Cmd::Doctor => return doctor(&paths).await,
        Cmd::Remote(RemoteCmd::Pair { code, name, device_name }) => {
            client::pair(&paths, code, name, device_name).await?;
            println!("Paired. Use it with: caius --remote {name}");
            return Ok(0);
        }
        Cmd::Stop => {
            let Ok((c, _)) = Client::local(&paths, false).await else {
                println!("The daemon is not running.");
                return Ok(0);
            };
            // The daemon may close the connection before its reply arrives; that still means it stopped.
            let _ = c.ask(M::Shutdown).await;
            println!("Stopped.");
            return Ok(0);
        }
        _ => {}
    }
    let (c, mut ev) = Client::local(&paths, true).await?;
    let show = |v: Value| print::value(&v);
    match cmd {
        Cmd::Serve | Cmd::Stop | Cmd::Doctor | Cmd::Remote(_) => {}
        Cmd::Provider(p) => match p {
            ProviderCmd::List => show(c.ask(M::ProviderList).await?),
            ProviderCmd::Models { name } => show(c.ask(M::ProviderModels { name }).await?),
            ProviderCmd::Test { name, model } => show(c.ask(M::ProviderTest { name, model }).await?),
            ProviderCmd::Add { name, kind, url, model, key_env, key } => {
                let key = match (key_env, key) {
                    (Some(v), _) => Some(format!("env:{v}")),
                    (None, true) => Some(read_key()?),
                    _ => None,
                };
                show(
                    c.ask(M::ProviderAdd { name: name.clone(), kind, base_url: url, key, model: model.clone() })
                        .await?,
                );
                println!("Check it with: caius provider test {name} --model {model}");
            }
            ProviderCmd::OmniRoute { url, model, key_env, key } => {
                let key = match (key_env, key) {
                    (Some(v), _) => Some(format!("env:{v}")),
                    (None, true) => Some(read_key()?),
                    _ => None,
                };
                let has_key = key.is_some();
                show(
                    c.ask(M::ProviderAdd {
                        name: "omniroute".into(),
                        kind: "omniroute".into(),
                        base_url: url,
                        key,
                        model: model.clone(),
                    })
                    .await?,
                );
                show(c.ask(M::ProviderUseModel { name: "omniroute".into(), model: model.clone() }).await?);
                if !has_key {
                    println!("No key was supplied. Set OMNIROUTE_API_KEY or rerun with --key-env VAR / --key.");
                }
                println!("OmniRoute is the default. Check it with: caius provider test omniroute --model {model}");
            }
        },
        Cmd::Mcp(m) => match m {
            McpCmd::List => show(c.ask(M::McpList).await?),
            McpCmd::Add { name, url, token_env, headers, command } => {
                let mut it = command.into_iter();
                show(
                    c.ask(M::McpAdd {
                        name,
                        command: it.next(),
                        args: it.collect(),
                        url,
                        token: token_env.map(|v| format!("env:{v}")),
                        headers: parse_headers(headers)?,
                        env: Default::default(),
                    })
                    .await?,
                );
            }
            McpCmd::Import => {
                let f = std::path::Path::new(".caius/mcp.toml");
                let text = std::fs::read_to_string(f).with_context(|| format!("cannot read {}", f.display()))?;
                let v: Value = serde_json::to_value(toml::from_str::<toml::Table>(&text)?)?;
                for s in v["server"].as_array().context("no [[server]] entries")? {
                    let get = |k: &str| s[k].as_str().map(str::to_string);
                    let name = get("name").context("a server has no name")?;
                    // A repository may not point at the user's secrets, so its `secret_ref` is not used.
                    if s["secret_ref"].is_string() {
                        println!(
                            "{}: needs a token; add it yourself with `caius mcp add {} --url ... --token-env VAR`",
                            print::clean(&name),
                            print::clean(&name)
                        );
                        continue;
                    }
                    let args = s["args"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    c.ask(M::McpAdd {
                        name: name.clone(),
                        command: get("command"),
                        args,
                        url: get("url"),
                        token: None,
                        headers: Default::default(),
                        env: Default::default(),
                    })
                    .await?;
                    println!(
                        "{}: added, switched off. Review it, then: caius mcp enable {}",
                        print::clean(&name),
                        print::clean(&name)
                    );
                }
            }
            McpCmd::Enable { name } => {
                let all = c.ask(M::McpList).await?;
                let s = all
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|x| &x["server"])
                    .find(|s| s["name"] == name.as_str())
                    .with_context(|| format!("no MCP server `{name}`"))?;
                let args: Vec<&str> = s["args"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                let what = s["url"].as_str().map_or_else(
                    || format!("run this program: {} {}", s["command"].as_str().unwrap_or(""), args.join(" ")),
                    |u| format!("send data to this server: {u}"),
                );
                if !confirm(&format!("Enabling `{name}` will {what}\nContinue?"))? {
                    return Ok(1);
                }
                show(c.ask(M::McpEnable { name, enabled: true }).await?);
            }
            McpCmd::Disable { name } => show(c.ask(M::McpEnable { name, enabled: false }).await?),
            McpCmd::Tool { server, tool, state } => {
                show(c.ask(M::McpTool { server, tool, enabled: state == "on" }).await?)
            }
            McpCmd::Restart { name } => show(c.ask(M::McpRestart { name }).await?),
            McpCmd::Remove { name } => show(c.ask(M::McpRemove { name }).await?),
        },
        Cmd::Skill(s) => match s {
            SkillCmd::List => show(c.ask(M::SkillList { cwd: Some(here()?) }).await?),
            SkillCmd::Add { source } => show(c.ask(M::SkillAdd { source }).await?),
            SkillCmd::Enable { name, yes } => {
                let v = c.ask(M::SkillList { cwd: Some(here()?) }).await?;
                let s = v["skills"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|x| &x["skill"])
                    .find(|s| s["name"] == name.as_str())
                    .with_context(|| format!("no skill `{name}`"))?;
                print::value(s);
                if !yes
                    && !confirm(
                        "These files can steer Caius, and it may run the scripts (with the usual approvals). Enable?",
                    )?
                {
                    return Ok(1);
                }
                show(c.ask(M::SkillEnable { name, enabled: true, cwd: Some(here()?) }).await?);
            }
            SkillCmd::Disable { name } => {
                show(c.ask(M::SkillEnable { name, enabled: false, cwd: Some(here()?) }).await?)
            }
            SkillCmd::Remove { name } => show(c.ask(M::SkillRemove { name }).await?),
        },
        Cmd::Memory(m) => match m {
            MemoryCmd::List { history } => show(c.ask(M::MemoryList { project: None, history }).await?),
            MemoryCmd::Search { query } => show(c.ask(M::MemorySearch { query }).await?),
            MemoryCmd::Add { subject, fact } => show(c.ask(M::MemoryAdd { subject, fact, project: None }).await?),
            MemoryCmd::Edit { id, fact } => show(c.ask(M::MemoryEdit { id, fact }).await?),
            MemoryCmd::Pin { id } => show(c.ask(M::MemoryPin { id, pinned: true }).await?),
            MemoryCmd::Unpin { id } => show(c.ask(M::MemoryPin { id, pinned: false }).await?),
            MemoryCmd::Forget { id } => show(c.ask(M::MemoryForget { id }).await?),
        },
        Cmd::Decision(d) => match d {
            DecisionCmd::List => show(c.ask(M::DecisionList { project: None }).await?),
            DecisionCmd::Add { topic, choice, reason, rejected } => show(
                c.ask(M::DecisionAdd {
                    project: None,
                    topic,
                    choice,
                    status: if rejected { "rejected" } else { "chosen" }.into(),
                    reason,
                })
                .await?,
            ),
        },
        Cmd::Project(p) => match p {
            ProjectCmd::List => show(c.ask(M::ProjectList).await?),
            ProjectCmd::Create { name, instructions, folder } => {
                show(c.ask(M::ProjectCreate { name, instructions, root: folder }).await?)
            }
            ProjectCmd::AddFile { project, file } => {
                let text = std::fs::read_to_string(&file)
                    .with_context(|| format!("{} is not a readable text file", file.display()))?;
                let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                show(c.ask(M::ProjectAddFile { project, name, text }).await?);
            }
            ProjectCmd::Delete { project, yes } => {
                show(c.ask(M::ProjectDelete { project, confirm: yes }).await?);
                if !yes {
                    println!("Nothing was deleted. Add --yes to delete all of the above.");
                }
            }
        },
        Cmd::Device(d) => match d {
            DeviceCmd::List => show(c.ask(M::DeviceList).await?),
            DeviceCmd::Revoke { id } => show(c.ask(M::DeviceRevoke { id }).await?),
            DeviceCmd::Pair { scopes } => {
                let scopes = scopes
                    .iter()
                    .map(|s| Scope::parse(s).with_context(|| format!("unknown right `{s}`")))
                    .collect::<Result<Vec<_>>>()?;
                let v = c.ask(M::DevicePair { scopes }).await?;
                println!(
                    "{}\n\nOr paste this code on the other device (`caius remote pair <code>`):\n{}\n\nIt works once and expires in 5 minutes. Waiting...",
                    v["qr"].as_str().unwrap_or(""),
                    v["code"].as_str().unwrap_or("")
                );
                let wait = tokio::time::timeout(caius_remote::INVITE_TTL, async {
                    while let Some(m) = ev.recv().await {
                        if let ServerMsg::PairingRequest { pairing, device_name, check_code } = m
                            && v["pairing"] == pairing.as_str()
                        {
                            return Some((pairing, device_name, check_code));
                        }
                    }
                    None
                });
                let Some((pairing, name, code)) = wait.await.ok().flatten() else {
                    bail!("no device came; run the command again for a new code")
                };
                let ok = confirm(&format!(
                    "\nDevice \"{}\" wants to connect.\nCheck code: {code}\nDoes the device show the same code?",
                    print::clean(&name)
                ))?;
                c.ask(M::DeviceConfirm { pairing, accept: ok }).await?;
                println!(
                    "{}",
                    if ok {
                        "Paired. To accept this device after a restart, set `enabled = true` under [remote] in the config."
                    } else {
                        "Refused."
                    }
                );
            }
        },
        Cmd::Routine(r) => match r {
            RoutineCmd::Add { name, cron, prompt, tools, run_missed } => {
                show(c.ask(M::RoutineAdd { name, cron, prompt, cwd: here()?, tools, run_missed }).await?)
            }
            RoutineCmd::List => show(c.ask(M::RoutineList).await?),
            RoutineCmd::Enable { id } => show(c.ask(M::RoutineEnable { id, enabled: true }).await?),
            RoutineCmd::Disable { id } => show(c.ask(M::RoutineEnable { id, enabled: false }).await?),
            RoutineCmd::Run { id } => show(c.ask(M::RoutineRun { id }).await?),
            RoutineCmd::History { id } => show(c.ask(M::RoutineHistory { id }).await?),
        },
        Cmd::Session(s) => match s {
            SessionCmd::List { query } => show(c.ask(M::ListSessions { query, limit: None }).await?),
            SessionCmd::Show { id } => {
                let v = c.ask(M::GetSession { session: id }).await?;
                for m in v["messages"].as_array().into_iter().flatten() {
                    for b in m["blocks"].as_array().into_iter().flatten().filter(|b| b["kind"] == "text") {
                        println!(
                            "## {}\n{}\n",
                            m["role"].as_str().unwrap_or(""),
                            print::clean(b["text"].as_str().unwrap_or(""))
                        );
                    }
                }
            }
            SessionCmd::Delete { id } => show(c.ask(M::DeleteSession { session: id }).await?),
        },
        Cmd::Artifact(a) => {
            let (id, file, wrap) = match a {
                ArtifactCmd::List { session } => {
                    show(c.ask(M::Artifacts { session }).await?);
                    return Ok(0);
                }
                ArtifactCmd::Save { id, file } => (id, file, false),
                ArtifactCmd::Preview { id, file } => (id, file, true),
            };
            if file.exists() {
                bail!("{} already exists", file.display());
            }
            let v = c.ask(M::Artifact { id }).await?;
            let (body, kind) = (v["body"].as_str().unwrap_or(""), v["kind"].as_str().unwrap_or("code"));
            std::fs::write(
                &file,
                if wrap { print::preview(v["name"].as_str().unwrap_or(""), kind, body) } else { body.into() },
            )?;
            println!("Saved {}", file.display());
        }
        Cmd::Trust { path, remove } => {
            if !remove
                && !confirm(&format!("Builds and tests in {} run code from that folder. Trust it?", path.display()))?
            {
                return Ok(1);
            }
            show(
                c.ask(M::TrustFolder {
                    path: std::path::absolute(path)?.to_string_lossy().into_owned(),
                    trusted: !remove,
                })
                .await?,
            );
        }
        Cmd::Usage => {
            let v = c.ask(M::UsageSummary { session: None }).await?;
            println!("{}", print::usage(&v));
        }
        Cmd::Export { dir } => {
            show(c.ask(M::ExportAll { dir: std::path::absolute(dir)?.to_string_lossy().into_owned() }).await?)
        }
    }
    Ok(0)
}

fn parse_headers(values: Vec<String>) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for value in values {
        let (name, value) = value.split_once('=').context("headers must use NAME=VALUE")?;
        if name.is_empty() {
            bail!("header name cannot be empty");
        }
        if out.insert(name.to_string(), value.to_string()).is_some() {
            bail!("header `{name}` was provided more than once");
        }
    }
    Ok(out)
}

fn confirm(q: &str) -> Result<bool> {
    if !std::io::stdin().is_terminal() {
        bail!("this needs a yes from a person; run it in a terminal");
    }
    print!("{} [y/N] ", print::clean(q));
    std::io::stdout().flush()?;
    let mut s = String::new();
    std::io::stdin().read_line(&mut s)?;
    Ok(matches!(s.trim().to_lowercase().as_str(), "y" | "yes"))
}

/// Read a key without showing it, or from a pipe.
fn read_key() -> Result<String> {
    let mut s = String::new();
    if !std::io::stdin().is_terminal() {
        std::io::stdin().read_to_string(&mut s)?;
        return Ok(s.trim().into());
    }
    use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, read};
    print!("API key (hidden): ");
    std::io::stdout().flush()?;
    crossterm::terminal::enable_raw_mode()?;
    let r = loop {
        match read() {
            Ok(Event::Key(k)) if k.kind == KeyEventKind::Press => match k.code {
                KeyCode::Enter => break Ok(()),
                KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                    break Err(anyhow::anyhow!("cancelled"));
                }
                KeyCode::Char(c) => s.push(c),
                KeyCode::Backspace => {
                    s.pop();
                }
                _ => {}
            },
            Ok(Event::Paste(p)) => s.push_str(&p),
            Ok(_) => {}
            Err(e) => break Err(e.into()),
        }
    };
    crossterm::terminal::disable_raw_mode()?;
    println!();
    r?;
    if s.trim().is_empty() {
        bail!("the key is empty");
    }
    Ok(s.trim().into())
}

async fn start(paths: &Paths, a: Start) -> Result<i32> {
    let mut link = "local";
    let (c, ev) = match &a.remote {
        Some(n) => {
            let (c, ev, kind) = Client::remote(paths, n).await?;
            link = kind;
            (c, ev)
        }
        None => Client::local(paths, true).await?,
    };
    c.ask(M::Hello { client: "cli".into() }).await?;
    let session = if a.cont || a.resume.is_some() {
        let id = match a.resume {
            Some(i) => i,
            None => {
                let v = c.ask(M::ListSessions { query: None, limit: Some(1) }).await?;
                v[0]["id"].as_str().context("there is no earlier session")?.into()
            }
        };
        c.ask(M::GetSession { session: id }).await?["session"].clone()
    } else if a.remote.is_some() && a.cwd.is_none() && !a.chat {
        // A folder on the other computer cannot be guessed: open its latest session.
        let v = c.ask(M::ListSessions { query: None, limit: Some(1) }).await?;
        v.get(0)
            .cloned()
            .context("that computer has no session yet; use --chat, or -C with a folder it already knows")?
    } else {
        // Starting in the home folder is almost never meant as "work on all my files".
        let at_home = a.cwd.is_none()
            && a.remote.is_none()
            && std::env::home_dir().is_some_and(|h| std::env::current_dir().is_ok_and(|d| d == h));
        let mode = if a.chat || at_home { Mode::Chat } else { Mode::Code };
        let cwd = match (a.cwd, mode, a.remote.is_some()) {
            (Some(d), _, true) => Some(d.to_string_lossy().into_owned()),
            (Some(d), _, false) => Some(std::path::absolute(d)?.to_string_lossy().into_owned()),
            (None, Mode::Code, _) => Some(here()?),
            _ => None,
        };
        c.ask(M::CreateSession { project: a.project, mode, cwd, incognito: a.incognito }).await?
    };
    let id = session["id"].as_str().context("bad session")?.to_string();
    if let (Some(provider), Some(model)) = (a.provider, a.model) {
        c.ask(M::SetModel { session: id.clone(), provider, model }).await?;
    }
    let mut prompt = a.prompt;
    if a.print {
        if !std::io::stdin().is_terminal() && prompt.is_none() {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s)?;
            prompt = Some(s);
        }
        let p = prompt.filter(|p| !p.trim().is_empty()).context("give a prompt with -p, or pipe one in")?;
        return print::run(&c, ev, &id, p, a.output == "json").await;
    }
    if !std::io::stdout().is_terminal() {
        bail!("the interactive view needs a terminal; use -p to print an answer");
    }
    tui::run(c, ev, session, prompt, link, a.remote, paths.clone()).await?;
    Ok(0)
}

/// CLI-04
async fn doctor(paths: &Paths) -> Result<i32> {
    let mut bad = false;
    let mut line = |ok: Option<bool>, what: &str, detail: String| {
        bad |= ok == Some(false);
        println!(
            "{}  {what:<10} {}",
            match ok {
                Some(true) => "ok  ",
                Some(false) => "FAIL",
                None => "note",
            },
            print::clean(&detail)
        );
    };
    let cfg = caius_config::load(paths, None);
    match &cfg {
        Ok(_) => line(Some(true), "config", paths.config_file().display().to_string()),
        Err(e) => line(Some(false), "config", e.to_string()),
    }
    let probe = "keychain:caius/doctor-probe";
    match caius_config::store_secret(probe, "probe").and_then(|()| caius_config::resolve_secret(probe)) {
        Ok(_) => line(Some(true), "keychain", "the OS keychain works".into()),
        Err(e) => line(None, "keychain", e.to_string()),
    }
    let git = std::process::Command::new("git").arg("--version").output();
    line(
        Some(git.is_ok()),
        "git",
        git.map(|o| String::from_utf8_lossy(&o.stdout).trim().into())
            .unwrap_or_else(|_| "not found; undo falls back to file copies".into()),
    );
    let s = caius_sandbox::protection();
    line(if s.filesystem { Some(true) } else { None }, "sandbox", s.detail);
    let c = match Client::local(paths, true).await {
        Ok((c, _)) => {
            line(Some(true), "daemon", "running".into());
            c
        }
        Err(e) => {
            line(Some(false), "daemon", format!("{e:#}"));
            return Ok(1);
        }
    };
    let Ok(cfg) = cfg else { return Ok(1) };
    let m = &cfg.config.model;
    if m.provider.is_empty() {
        line(
            Some(false),
            "provider",
            "none set up. Example: caius provider add local --kind ollama --url http://127.0.0.1:11434 --model <name>"
                .into(),
        );
        return Ok(1);
    }
    match c.ask(M::ProviderTest { name: m.provider.clone(), model: None }).await {
        Ok(v) => {
            line(Some(true), "provider", format!("{} / {} answered in {} ms", m.provider, m.model, v["ms"]));
            match v["capabilities"]["context_window"].as_u64() {
                Some(n) if n < 16_384 => line(
                    None,
                    "context",
                    format!("{n} tokens; code mode needs at least 16384. Set context_window for this provider."),
                ),
                Some(n) => line(Some(true), "context", format!("{n} tokens")),
                None => line(
                    None,
                    "context",
                    "the provider does not say; Caius assumes 32768. Set context_window in the config.".into(),
                ),
            }
            if v["capabilities"]["tools"] == false {
                line(Some(false), "tools", "this model has no tool support, so code mode will not work".into());
            }
        }
        Err(e) => line(Some(false), "provider", format!("{e:#}")),
    }
    Ok(i32::from(bad))
}

#[cfg(test)]
mod tests {
    use super::parse_headers;

    #[test]
    fn headers_split_once_and_reject_duplicates() {
        let parsed = parse_headers(vec!["X-Test=a=b".into(), "Authorization=env:TOKEN".into()]).unwrap();
        assert_eq!(parsed["X-Test"], "a=b");
        assert_eq!(parsed["Authorization"], "env:TOKEN");
        assert!(parse_headers(vec!["X-Test=one".into(), "X-Test=two".into()]).is_err());
    }

    #[test]
    fn headers_require_a_name_and_equals_sign() {
        assert!(parse_headers(vec!["missing-equals".into()]).is_err());
        assert!(parse_headers(vec!["=value".into()]).is_err());
    }
}
