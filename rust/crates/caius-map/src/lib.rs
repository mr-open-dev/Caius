//! One small map of a whole project.
//!
//! An AI that starts on a project opens dozens of files just to find out where things are. This
//! crate reads the source once and keeps a map: the parts of the project, which part uses which,
//! the files that matter most and what they declare, with line numbers. The model reads the map
//! first and then opens only the files it needs. A person sees the same map as a diagram.
//!
//! Every line between two parts comes from the code. `Stated` means an import says so. `Inferred`
//! means a name that only one file declares is used elsewhere. Nothing is guessed by a model.
//!
//! Ideas taken from open source tools, without copying code: few parts and links checked against
//! the code (GitDiagram, MIT), links that say how they are known (Graphify, MIT), importance
//! computed from the links (aider, Apache-2.0).
#![forbid(unsafe_code)]

pub mod draw;
mod links;
mod parts;
mod scan;
#[cfg(feature = "walk")]
mod walk;

pub use scan::language;
#[cfg(feature = "walk")]
pub use walk::{read_folder, write_files};

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Lang {
    Rust,
    /// TypeScript, JavaScript, Vue and Svelte
    Script,
    Python,
    Go,
    /// Java, Kotlin, Scala, C#, Swift, Dart
    Classy,
    C,
    Ruby,
    Php,
    Shell,
    Html,
    Css,
    Sql,
    Text,
    Config,
    Other,
}

#[derive(Debug, Clone, Default)]
pub struct SourceFile {
    /// Relative to the project, with forward slashes.
    pub path: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Symbol {
    pub name: String,
    pub kind: String,
    pub line: u32,
    pub signature: String,
    pub public: bool,
    /// The type a method belongs to.
    pub owner: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileNode {
    pub path: String,
    pub lang: Lang,
    pub lines: u32,
    pub bytes: u32,
    pub about: Option<String>,
    pub symbols: Vec<Symbol>,
    pub part: usize,
    /// 0 to 1: how much the rest of the project leans on this file.
    pub rank: f32,
    /// The program starts here.
    pub entry: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Proof {
    /// An import in the code says so.
    Stated,
    /// A name declared in only one file is used here.
    Inferred,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Link {
    pub from: usize,
    pub to: usize,
    pub weight: u32,
    pub proof: Proof,
    /// Line of the import, or 0.
    pub line: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Part {
    pub id: usize,
    pub name: String,
    pub dir: String,
    /// program, library, tests or files
    pub kind: String,
    pub about: Option<String>,
    /// Most important first.
    pub files: Vec<usize>,
    pub lines: u32,
    pub rank: f32,
    /// Names of the main things it declares.
    pub holds: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartLink {
    pub from: usize,
    pub to: usize,
    pub weight: u32,
    pub files: u32,
    pub proof: Proof,
    /// One place in the code that shows the link: file, file it uses, line.
    pub example: (usize, usize, u32),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectMap {
    pub name: String,
    pub files: Vec<FileNode>,
    pub links: Vec<Link>,
    pub parts: Vec<Part>,
    pub part_links: Vec<PartLink>,
    pub lines: u32,
    pub bytes: u64,
}

/// Shortens text without cutting a character in half.
pub fn clip(s: &str, max: usize) -> &str {
    if s.len() <= max { s } else { &s[..s.floor_char_boundary(max)] }
}

/// The same rough count the Caius engine uses: four bytes per token.
pub fn tokens(bytes: usize) -> usize {
    bytes.div_ceil(4)
}

/// Keeps parsed files between runs, so that only changed files are read again.
#[derive(Default)]
pub struct Mapper {
    seen: HashMap<String, (u64, scan::Parsed)>,
    /// Files parsed in the last run.
    pub parsed: usize,
}

fn hash(s: &str) -> u64 {
    // FNV-1a over 8 byte steps. This spots changes; it protects nothing.
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ s.len() as u64;
    let (steps, rest) = s.as_bytes().as_chunks::<8>();
    for b in steps {
        h = (h ^ u64::from_le_bytes(*b)).wrapping_mul(0x0100_0000_01b3);
        h ^= h >> 29;
    }
    rest.iter().for_each(|b| h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
    h
}

impl Mapper {
    pub fn update(&mut self, name: &str, files: &[SourceFile]) -> ProjectMap {
        self.parsed = 0;
        let now: HashSet<&str> = files.iter().map(|f| f.path.as_str()).collect();
        self.seen.retain(|k, _| now.contains(k.as_str()));
        for f in files {
            let h = hash(&f.text);
            if self.seen.get(&f.path).is_none_or(|(old, _)| *old != h) {
                self.seen.insert(f.path.clone(), (h, scan::parse(&f.path, &f.text, language(&f.path))));
                self.parsed += 1;
            }
        }
        let parsed: Vec<scan::Parsed> = files.iter().map(|f| self.seen[&f.path].1.clone()).collect();
        let mut nodes: Vec<FileNode> = files
            .iter()
            .zip(&parsed)
            .map(|(f, p)| FileNode {
                path: f.path.clone(),
                lang: language(&f.path),
                lines: f.text.lines().count() as u32,
                bytes: f.text.len() as u32,
                about: p.about.clone(),
                symbols: p.symbols.clone(),
                part: 0,
                rank: 0.0,
                entry: p.has_main && !f.path.contains("test") && !f.path.contains("example"),
            })
            .collect();
        let packs = links::Packages::read(files);
        let links = links::find(&nodes, &parsed, &packs);
        let ranks = parts::rank(&nodes, &links);
        nodes.iter_mut().zip(ranks).for_each(|(n, r)| n.rank = r);
        let (parts, part_links) = parts::build(&mut nodes, &links, &packs);
        ProjectMap {
            name: name.into(),
            lines: nodes.iter().map(|f| f.lines).sum(),
            bytes: nodes.iter().map(|f| u64::from(f.bytes)).sum(),
            files: nodes,
            links,
            parts,
            part_links,
        }
    }
}

/// Words of a request that say nothing about the code.
const SMALL_WORDS: &[&str] = &[
    "when", "with", "that", "this", "from", "into", "then", "than", "after", "before", "should", "make", "have",
    "does", "file", "files", "code", "please", "what", "where", "which", "there", "they", "them", "some", "want",
    "need", "like", "also", "only", "just", "will", "would", "could", "about", "change",
];

impl ProjectMap {
    pub fn build(name: &str, files: &[SourceFile]) -> Self {
        Mapper::default().update(name, files)
    }

    /// What reading every file would cost.
    pub fn source_tokens(&self) -> usize {
        tokens(self.bytes as usize)
    }

    pub fn file(&self, path: &str) -> Option<usize> {
        self.files.iter().position(|f| f.path == path).or_else(|| {
            let mut near = self.files.iter().enumerate().filter(|(_, f)| f.path.ends_with(path));
            near.next().map(|x| x.0).filter(|_| near.next().is_none())
        })
    }

    fn uses(&self, part: usize) -> (Vec<&str>, Vec<&str>) {
        let mut down: Vec<&PartLink> = self.part_links.iter().filter(|l| l.from == part).collect();
        let mut up: Vec<&PartLink> = self.part_links.iter().filter(|l| l.to == part).collect();
        down.sort_by_key(|l| std::cmp::Reverse(l.weight));
        up.sort_by_key(|l| std::cmp::Reverse(l.weight));
        let name = |i: usize| self.parts[i].name.as_str();
        (down.iter().map(|l| name(l.to)).collect(), up.iter().map(|l| name(l.from)).collect())
    }

    /// The map as the model reads it, within a token budget: parts, diagram, then the outline of the
    /// most important files for as long as there is room. `about` moves files that fit a task up.
    pub fn for_model(&self, budget: usize, about: &str) -> String {
        let mut out = format!(
            "# Map of {}\n\n{} files, {} lines. Reading all of it costs about {} tokens. Read this map first, then open only the files you need.\n",
            self.name,
            self.files.len(),
            self.lines,
            self.source_tokens()
        );
        let fits = self.fitting(about, 6);
        if !fits.is_empty() {
            out.push_str("\n## Files that fit the task\n\n");
            for (i, names) in fits {
                out.push_str(&format!(
                    "- {}{}\n",
                    self.files[i].path,
                    if names.is_empty() { String::new() } else { format!(": {}", names.join(", ")) }
                ));
            }
        }
        out.push_str("\n## Parts\n\n");
        let mut order: Vec<&Part> = self.parts.iter().collect();
        order.sort_by(|a, b| b.rank.total_cmp(&a.rank).then(b.lines.cmp(&a.lines)));
        for p in order {
            let (down, up) = self.uses(p.id);
            let mut l = format!(
                "- **{}** `{}` ({}, {} lines)",
                p.name,
                if p.dir.is_empty() { "." } else { &p.dir },
                p.kind,
                p.lines
            );
            if let Some(a) = &p.about {
                l.push_str(&format!(": {a}"));
            }
            if !p.holds.is_empty() {
                l.push_str(&format!(". Has {}", p.holds.join(", ")));
            }
            if !down.is_empty() {
                l.push_str(&format!(". Uses {}", down.iter().take(6).copied().collect::<Vec<_>>().join(", ")));
            }
            if !up.is_empty() {
                l.push_str(&format!(". Used by {}", up.iter().take(5).copied().collect::<Vec<_>>().join(", ")));
            }
            l.push('\n');
            if tokens(out.len() + l.len()) > budget {
                break;
            }
            out.push_str(&l);
        }
        let pic = format!(
            "\n## Diagram\n\nAn arrow points to what is used. Dashed: inferred from a shared name.\n\n```mermaid\n{}```\n",
            draw::mermaid(self)
        );
        if tokens(out.len() + pic.len()) <= budget {
            out.push_str(&pic);
        }
        let head = "\n## Key files\n\nLine numbers are exact.\n";
        let mut room = budget.saturating_sub(tokens(out.len() + head.len()));
        let mut body = String::new();
        for i in self.ranked(about) {
            let part = self.outline(i, 9);
            let cost = tokens(part.len());
            if cost > room {
                break;
            }
            room -= cost;
            body.push_str(&part);
        }
        if !body.is_empty() {
            out.push_str(head);
            out.push_str(&body);
        }
        out
    }

    fn words(about: &str) -> Vec<String> {
        about
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|w| w.len() > 3)
            .map(str::to_lowercase)
            .filter(|w| !SMALL_WORDS.contains(&w.as_str()))
            .collect()
    }

    /// Files whose path or names contain words of the task, with those names and their lines.
    pub fn fitting(&self, about: &str, most: usize) -> Vec<(usize, Vec<String>)> {
        let words = Self::words(about);
        let mut v: Vec<(usize, usize, Vec<String>)> = vec![];
        for (i, f) in self.files.iter().enumerate().filter(|(_, f)| !f.symbols.is_empty()) {
            let path = f.path.to_lowercase();
            let seen = |w: &&String| {
                path.contains(w.as_str()) || f.symbols.iter().any(|s| s.name.to_lowercase().contains(w.as_str()))
            };
            let exact = words.iter().filter(|w| f.symbols.iter().any(|s| s.name.eq_ignore_ascii_case(w))).count();
            let in_path = words.iter().filter(|w| path.contains(w.as_str())).count();
            let hits = words.iter().filter(seen).count() * 2 + in_path + exact * 3;
            if hits > 0 {
                let names = f
                    .symbols
                    .iter()
                    .filter(|s| words.iter().any(|w| s.name.to_lowercase().contains(w.as_str())))
                    .take(6);
                v.push((hits, i, names.map(|s| format!("{} {}", s.name, s.line)).collect()));
            }
        }
        v.sort_by(|a, b| b.0.cmp(&a.0).then(self.files[b.1].rank.total_cmp(&self.files[a.1].rank)));
        v.into_iter().take(most).map(|(_, i, n)| (i, n)).collect()
    }

    /// Files by importance; words from the task lift files and symbols that mention them.
    pub fn ranked(&self, about: &str) -> Vec<usize> {
        let words = Self::words(about);
        let mut v: Vec<(f32, usize)> = self
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| !f.symbols.is_empty())
            .map(|(i, f)| {
                let path = f.path.to_lowercase();
                let hit = words.iter().filter(|w| path.contains(w.as_str())).count() as f32 * 1.2
                    + words
                        .iter()
                        .filter(|w| f.symbols.iter().any(|s| s.name.to_lowercase().contains(w.as_str())))
                        .count() as f32
                        * 0.6;
                (f.rank + hit, i)
            })
            .collect();
        v.sort_by(|a, b| b.0.total_cmp(&a.0).then(self.files[a.1].path.cmp(&self.files[b.1].path)));
        v.into_iter().map(|x| x.1).collect()
    }

    /// One file with its main declarations.
    pub fn outline(&self, file: usize, most: usize) -> String {
        let f = &self.files[file];
        let mut out = format!("\n{} ({} lines)", f.path, f.lines);
        if let Some(a) = &f.about {
            out.push_str(&format!(": {a}"));
        }
        out.push('\n');
        let mut s: Vec<&Symbol> = f.symbols.iter().collect();
        s.sort_by_key(|s| (!s.public, matches!(s.kind.as_str(), "method" | "macro"), s.line));
        let more = s.len().saturating_sub(most);
        s.truncate(most);
        s.sort_by_key(|s| s.line);
        for x in s {
            out.push_str(&format!("  {}: {}\n", x.line, x.signature));
        }
        if more > 0 {
            out.push_str(&format!("  and {more} more\n"));
        }
        out
    }

    /// Where a name is declared. Exact names first.
    pub fn find(&self, name: &str, most: usize) -> Vec<(usize, &Symbol)> {
        let low = name.to_lowercase();
        let mut hits: Vec<(usize, &Symbol)> = self
            .files
            .iter()
            .enumerate()
            .flat_map(|(i, f)| f.symbols.iter().map(move |s| (i, s)))
            .filter(|(_, s)| s.name.to_lowercase().contains(&low))
            .collect();
        hits.sort_by(|a, b| {
            let key = |x: &(usize, &Symbol)| (x.1.name != name, x.1.name.to_lowercase() != low, x.1.name.len());
            key(a).cmp(&key(b)).then(self.files[b.0].rank.total_cmp(&self.files[a.0].rank))
        });
        hits.truncate(most);
        hits
    }

    /// (files it uses, files that use it)
    pub fn around(&self, file: usize) -> (Vec<&Link>, Vec<&Link>) {
        (self.links.iter().filter(|l| l.from == file).collect(), self.links.iter().filter(|l| l.to == file).collect())
    }

    /// Every file that could feel a change to this one, nearest first, with the distance.
    pub fn reach(&self, file: usize) -> Vec<(usize, u32)> {
        let mut far: HashMap<usize, u32> = HashMap::from([(file, 0)]);
        let mut todo = VecDeque::from([file]);
        while let Some(i) = todo.pop_front() {
            let d = far[&i];
            for l in self.links.iter().filter(|l| l.to == i && l.proof == Proof::Stated) {
                if let std::collections::hash_map::Entry::Vacant(e) = far.entry(l.from) {
                    e.insert(d + 1);
                    todo.push_back(l.from);
                }
            }
        }
        let mut v: Vec<(usize, u32)> = far.into_iter().filter(|x| x.0 != file).collect();
        v.sort_by(|a, b| a.1.cmp(&b.1).then(self.files[b.0].rank.total_cmp(&self.files[a.0].rank)));
        v
    }

    /// Answers a question a model asks with a tool call: a part, a file, or a name.
    pub fn look(&self, what: &str) -> String {
        let what = what.trim().trim_matches('`');
        if let Some(p) = self.parts.iter().find(|p| p.name == what || p.dir == what) {
            let (down, up) = self.uses(p.id);
            let mut out = format!(
                "{} ({})\n{}\nUses: {}\nUsed by: {}\n",
                p.name,
                p.dir,
                p.about.as_deref().unwrap_or(""),
                down.join(", "),
                up.join(", ")
            );
            for i in p.files.iter().filter(|i| !self.files[**i].symbols.is_empty()).take(14) {
                out.push_str(&self.outline(*i, 12));
            }
            return out;
        }
        if let Some(i) = self.file(what) {
            let (down, up) = self.around(i);
            let list = |v: Vec<usize>| v.iter().map(|i| self.files[*i].path.as_str()).collect::<Vec<_>>().join(", ");
            let far = self.reach(i);
            return format!(
                "{}\nUses: {}\nUsed by: {}\nA change here can reach {} files.\n",
                self.outline(i, 60).trim_start(),
                list(down.iter().map(|l| l.to).collect()),
                list(up.iter().map(|l| l.from).collect()),
                far.len()
            );
        }
        let hits = self.find(what, 12);
        if hits.is_empty() {
            return format!("Nothing on the map is called {what}. Search the text of the files instead.\n");
        }
        hits.iter().map(|(i, s)| format!("{}:{} {}\n", self.files[*i].path, s.line, s.signature)).collect()
    }
}

#[cfg(test)]
mod tests;
