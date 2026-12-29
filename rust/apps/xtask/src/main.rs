//! Project tasks. `cargo xtask ui` builds the interface for the desktop app.
//! `cargo xtask ui <folder>` also copies it there, for a web server to deliver.
//! `cargo xtask server <folder>` builds the server half of the web version for Node.
//! wasm-bindgen runs as a library, so its version always matches `Cargo.lock`.
#![forbid(unsafe_code)]

use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::process::Command;

/// The server half: a module that Next.js loads (src/lib/host.ts).
fn server(folder: PathBuf) -> Result<()> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize()?;
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let target = std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from);
    let ok = Command::new(cargo)
        .args(["build", "-p", "caius-server", "--target", "wasm32-unknown-unknown", "--release"])
        .current_dir(&root)
        .status()?;
    if !ok.success() {
        bail!("the server did not build");
    }
    wasm_bindgen_cli_support::Bindgen::new()
        .input_path(target.join("wasm32-unknown-unknown/release/caius_server.wasm"))
        .web(true)?
        .omit_default_module_path(true)
        .typescript(false)
        .remove_name_section(true)
        .remove_producers_section(true)
        .generate(&folder)
        .context("wasm-bindgen")?;
    println!("Server built in {}", folder.display());
    Ok(())
}

fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("ui") => {}
        Some("server") => {
            return server(std::env::args_os().nth(2).map_or_else(|| "../src/server".into(), PathBuf::from));
        }
        _ => bail!("usage: cargo xtask ui [folder] | cargo xtask server [folder]"),
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize()?;
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let target = std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from);
    let ok = Command::new(cargo)
        .args(["build", "-p", "caius-ui", "--target", "wasm32-unknown-unknown", "--release"])
        .current_dir(&root)
        .status()?;
    if !ok.success() {
        bail!("the interface did not build. With rustup, first run: rustup target add wasm32-unknown-unknown");
    }
    let (ui, dist) = (root.join("apps/caius-ui"), root.join("apps/caius-ui/dist"));
    std::fs::create_dir_all(&dist)?;
    wasm_bindgen_cli_support::Bindgen::new()
        .input_path(target.join("wasm32-unknown-unknown/release/caius-ui.wasm"))
        .web(true)?
        .typescript(false)
        .remove_name_section(true)
        .remove_producers_section(true)
        .generate(&dist)
        .context("wasm-bindgen")?;
    for f in ["index.html", "style.css", "boot.js", "host.js", "voice.js"] {
        std::fs::copy(ui.join(f), dist.join(f)).with_context(|| f.to_string())?;
    }
    let fonts = ["google-sans.woff2", "google-sans-license.txt", "source-serif.woff2", "source-serif-license.txt"];
    std::fs::create_dir_all(dist.join("fonts"))?;
    for f in fonts {
        std::fs::copy(ui.join("fonts").join(f), dist.join("fonts").join(f)).with_context(|| f.to_string())?;
    }
    // The speech engine is large, so the repository holds one copy, next to the web app.
    // The Plugins page reads the app list from /caius/apps.json, which the web version serves from public/caius.
    std::fs::create_dir_all(dist.join("caius"))?;
    std::fs::copy(root.join("../public/caius/apps.json"), dist.join("caius").join("apps.json")).context("apps.json")?;
    let voice = root.join("../public/caius/voice");
    std::fs::create_dir_all(dist.join("voice"))?;
    for f in std::fs::read_dir(&voice).with_context(|| voice.display().to_string())?.flatten() {
        std::fs::copy(f.path(), dist.join("voice").join(f.file_name()))?;
    }
    if let Some(web) = std::env::args_os().nth(2).map(PathBuf::from) {
        std::fs::create_dir_all(web.join("fonts"))?;
        for f in ["style.css", "boot.js", "host.js", "voice.js", "caius-ui.js", "caius-ui_bg.wasm"] {
            std::fs::copy(dist.join(f), web.join(f)).with_context(|| f.to_string())?;
        }
        for f in fonts {
            std::fs::copy(dist.join("fonts").join(f), web.join("fonts").join(f)).with_context(|| f.to_string())?;
        }
        println!("Copied to {}", web.display());
    }
    println!("Interface built in {}", dist.display());
    Ok(())
}
