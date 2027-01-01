//! Reads a project folder and keeps the map files in it up to date.

use crate::{ProjectMap, SourceFile, draw};
use std::io;
use std::path::Path;

const MAX_FILE: u64 = 512 * 1024;
const MAX_FILES: usize = 20_000;

/// Files that may hold keys never enter the map, so they never reach a model through it.
fn secret(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with(".env")
        || n.ends_with(".pem")
        || n.ends_with(".key")
        || n.ends_with(".p12")
        || n.contains("credential")
        || n.starts_with("id_rsa")
        || n.starts_with("id_ed25519")
}

fn skip(name: &str) -> bool {
    matches!(
        name,
        "package-lock.json" | "Cargo.lock" | "yarn.lock" | "pnpm-lock.yaml" | "HANDOFF.md" | "poetry.lock" | "go.sum"
    ) || name.ends_with(".min.js")
        || name.ends_with(".min.css")
        || name.ends_with(".map")
        || name.ends_with(".svg")
}

/// Text files of the project. Respects `.gitignore`; leaves out hidden, large, generated and secret files.
pub fn read_folder(root: &Path) -> Vec<SourceFile> {
    let mut out = vec![];
    for e in ignore::WalkBuilder::new(root).hidden(true).max_filesize(Some(MAX_FILE)).build().flatten() {
        let name = e.file_name().to_string_lossy();
        if !e.file_type().is_some_and(|t| t.is_file()) || secret(&name) || skip(&name) {
            continue;
        }
        let path = e.path();
        let rel = path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/");
        if rel.split('/').any(|p| matches!(p, "node_modules" | "target" | "dist" | "vendor" | "__pycache__"))
            || rel.starts_with(".caius/")
        {
            continue;
        }
        if crate::language(&rel) == crate::Lang::Other {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path) else { continue };
        // One very long line means generated code.
        if text.len() > 20_000 && text.lines().count() < text.len() / 1500 {
            continue;
        }
        out.push(SourceFile { path: rel, text });
        if out.len() >= MAX_FILES {
            break;
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Writes `.caius/map.md` for the model and `.caius/map.svg` for people. Returns whether anything changed.
pub fn write_files(root: &Path, map: &ProjectMap, budget: usize) -> io::Result<bool> {
    let dir = root.join(".caius");
    std::fs::create_dir_all(&dir)?;
    let mut changed = false;
    for (name, text) in [("map.md", map.for_model(budget, "")), ("map.svg", draw::svg(map))] {
        let to = dir.join(name);
        if std::fs::read_to_string(&to).is_ok_and(|old| old == text) {
            continue;
        }
        // Written beside the old file and then swapped, so a reader never sees half a map.
        let tmp = dir.join(format!("{name}.new"));
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &to)?;
        changed = true;
    }
    Ok(changed)
}
