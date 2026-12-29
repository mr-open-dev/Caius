//! `cargo run -p caius-map --example map -- <folder> [tokens]` writes `.caius/map.md` and `.caius/map.svg`.
//! A third word writes the whole map as JSON to that file.
use std::path::PathBuf;
use std::time::Instant;

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(args.next().unwrap_or_else(|| ".".into())).canonicalize()?;
    let budget = args.next().and_then(|b| b.parse().ok()).unwrap_or(4000);
    let name = root.file_name().map_or("project".into(), |n| n.to_string_lossy().into_owned());
    let t = Instant::now();
    let files = caius_map::read_folder(&root);
    let read = t.elapsed();
    let mut mapper = caius_map::Mapper::default();
    let map = mapper.update(&name, &files);
    let first = t.elapsed() - read;
    let t = Instant::now();
    mapper.update(&name, &files);
    let again = t.elapsed();
    caius_map::write_files(&root, &map, budget)?;
    let text = map.for_model(budget, "");
    if let Some(to) = args.next() {
        // Private helpers are left out: the page shows what a file offers to others.
        let mut small = map.clone();
        small.files.iter_mut().for_each(|f| f.symbols.retain(|s| s.public));
        std::fs::write(to, serde_json::to_string(&small)?)?;
    }
    println!(
        "{} files, {} lines, {} parts, {} links between parts\nreading {read:.0?}, first map {first:.0?}, unchanged again {again:.0?}\nall source: {} tokens, map: {} tokens",
        map.files.len(),
        map.lines,
        map.parts.len(),
        map.part_links.len(),
        map.source_tokens(),
        caius_map::tokens(text.len())
    );
    Ok(())
}
