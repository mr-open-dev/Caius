//! `caius-browser`: a window, a headless command and an MCP server around one page engine.
#![forbid(unsafe_code)]
// No console window behind the browser on Windows. Output still reaches a terminal or a pipe.
#![cfg_attr(all(windows, feature = "window", not(debug_assertions)), windows_subsystem = "windows")]

mod mcp;
#[cfg(feature = "window")]
mod window;

use caius_browse::View;
use caius_browse::policy::{Policy, Scripts, Who};
use caius_browse::tools::Browser;
use std::path::PathBuf;
use std::process::ExitCode;

/// mimalloc gives memory back to the system sooner than the default allocator, which matters for a
/// program that opens a page, draws it and exits. It is also faster for many small allocations.
#[cfg(feature = "mimalloc")]
#[global_allocator]
static MEMORY: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Resident memory of this process, in bytes. Linux only; other systems report 0.
fn rss() -> u64 {
    #[cfg(target_os = "linux")]
    {
        let s = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
        s.split_whitespace().nth(1).and_then(|p| p.parse::<u64>().ok()).unwrap_or(0) * 4096
    }
    #[cfg(not(target_os = "linux"))]
    {
        0
    }
}

const HELP: &str = "caius-browser [address]            open a window
caius-browser shot <address> [-o page.png] [--full]
caius-browser read <address>       the page as text, with numbers for links and fields
caius-browser review <address>     check contrast, sizes, labels, width and script errors
caius-browser mcp                  tools for an AI on standard input and output
caius-browser map [--tokens 4000]  write .caius/map.md and .caius/map.svg for this folder

Options
  --size 1280x800     size of the window or picture
  --scale 2           pixels per CSS pixel
  --dark              dark color scheme
  --scripts off|own|on   own: only for pages on this computer (this is how it starts)
  --allow host:port   the AI may open this private address without asking (mcp)
  --folder <path>     files in this folder may be opened (the current folder if left out)
  --time              print how long each step took";

struct Args {
    words: Vec<String>,
    out: Option<PathBuf>,
    full: bool,
    time: bool,
    tokens: usize,
    folder: PathBuf,
    policy: Policy,
    view: View,
}

fn parse() -> Result<Args, String> {
    let here = std::env::current_dir().unwrap_or_default();
    let mut a = Args {
        words: vec![],
        out: None,
        full: false,
        time: false,
        tokens: 4000,
        folder: here,
        policy: Policy::default(),
        view: View::default(),
    };
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        let mut next = |what: &str| it.next().ok_or(format!("{what} needs a value"));
        match x.as_str() {
            "-h" | "--help" => return Err(HELP.into()),
            "-V" | "--version" => return Err(format!("caius-browser {}", env!("CARGO_PKG_VERSION"))),
            "-o" | "--out" => a.out = Some(next(&x)?.into()),
            "--full" => a.full = true,
            "--time" => a.time = true,
            "--dark" => a.view.dark = true,
            "--tokens" => a.tokens = next(&x)?.parse().map_err(|_| "--tokens needs a number")?,
            "--scale" => {
                a.view.scale = next(&x)?.parse::<f32>().map_err(|_| "--scale needs a number")?.clamp(0.25, 4.0)
            }
            "--folder" => a.folder = next(&x)?.into(),
            "--allow" => {
                a.policy.agent_private.insert(next(&x)?);
            }
            "--size" => {
                let v = next(&x)?;
                let (w, h) = v
                    .split_once('x')
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                    .ok_or("--size looks like 1280x800")?;
                (a.view.width, a.view.height) = (w, h);
            }
            "--scripts" => {
                a.policy.scripts = match next(&x)?.as_str() {
                    "off" => Scripts::Off,
                    "own" => Scripts::OwnApps,
                    "on" => Scripts::On,
                    _ => return Err("--scripts is off, own or on".into()),
                }
            }
            _ if x.starts_with('-') => return Err(format!("{x} is not an option\n\n{HELP}")),
            _ => a.words.push(x),
        }
    }
    a.policy.folders.push(a.folder.clone());
    Ok(a)
}

/// A path that exists is a file; everything else is an address or a search.
fn address(t: &str) -> String {
    std::fs::canonicalize(t)
        .ok()
        .and_then(|p| url::Url::from_file_path(p).ok())
        .map_or(t.to_string(), |u| u.to_string())
}

fn run() -> Result<(), String> {
    let a = parse()?;
    let word = |i: usize| a.words.get(i).map(String::as_str);
    let io = |e: std::io::Error| e.to_string();
    match word(0) {
        Some("mcp") => return mcp::serve(a.folder, a.policy, a.view).map_err(io),
        Some("map") => {
            let files = caius_map::read_folder(&a.folder);
            let name = a
                .folder
                .canonicalize()
                .ok()
                .and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
                .unwrap_or("project".into());
            let map = caius_map::ProjectMap::build(&name, &files);
            caius_map::write_files(&a.folder, &map, a.tokens).map_err(io)?;
            println!("{} files, {} parts. Wrote .caius/map.md and .caius/map.svg.", map.files.len(), map.parts.len());
            return Ok(());
        }
        Some(cmd @ ("shot" | "read" | "review")) => {
            let mut b = Browser::new(a.policy, a.view);
            b.open(&address(word(1).ok_or("Which address?")?), Who::Person).map_err(|e| e.to_string())?;
            match cmd {
                "read" => print!("{}", b.page.read(200_000)),
                "review" => print!("{}", b.page.review_text()),
                _ => {
                    let t = std::time::Instant::now();
                    if a.full {
                        b.load_all();
                    }
                    let f = if a.full { b.page.frame_full(16_000) } else { b.page.frame() };
                    let paint = t.elapsed();
                    let to = a.out.unwrap_or("page.png".into());
                    std::fs::write(&to, f.png()).map_err(io)?;
                    println!("{} ({}x{}) {}", to.display(), f.width, f.height, b.page.title());
                    if a.time {
                        println!("paint {:.1} ms", paint.as_secs_f64() * 1000.0);
                        println!("memory {:.1} MB", rss() as f64 / 1_048_576.0);
                    }
                }
            }
            if a.time {
                let t = b.times;
                println!(
                    "fetch {:.1}, parse {:.1}, files {:.1}, scripts {:.1}, layout {:.1} ms",
                    t.fetch, t.parse, t.parts, t.scripts, t.layout
                );
            }
            for n in b.page.notes.iter().filter(|n| n.level != "log").take(20) {
                eprintln!("{}: {}", n.level, n.text);
            }
            return Ok(());
        }
        _ => {}
    }
    #[cfg(feature = "window")]
    return window::open(a.policy, a.view, word(0).map(address), a.folder);
    #[cfg(not(feature = "window"))]
    Err(format!("This build has no window.\n\n{HELP}"))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.starts_with("caius-browser ") => {
            println!("{e}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
