//! Groups files into the few parts a person would draw on a whiteboard.

use crate::links::Packages;
use crate::{FileNode, Lang, Link, Part, PartLink, Proof};
use std::collections::{BTreeMap, HashMap};

/// More boxes than this stop being a picture.
pub const MOST: usize = 34;
const FEWEST: usize = 9;

fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |x| x.0)
}

fn code(f: &FileNode) -> bool {
    !matches!(f.lang, Lang::Config | Lang::Text | Lang::Other)
}

/// The folder one level below `base` on the way to `path`, or `base` itself for files directly in it.
fn step<'a>(base: &str, path: &'a str) -> &'a str {
    let from = if base.is_empty() { 0 } else { base.len() + 1 };
    match path[from.min(path.len())..].find('/') {
        Some(i) => &path[..from + i],
        None => &path[..base.len()],
    }
}

/// Folders that only hold other folders: splitting looks through them.
fn dive(base: &str, files: &[usize], all: &[FileNode]) -> String {
    let mut at = base.to_string();
    loop {
        let mut next = files.iter().filter(|i| code(&all[**i])).map(|i| step(&at, &all[*i].path));
        let Some(first) = next.next() else { return at };
        if first == at || !next.all(|n| n == first) {
            return at;
        }
        at = first.to_string();
    }
}

pub fn group(files: &[FileNode], packs: &Packages) -> Vec<(String, Vec<usize>)> {
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, f) in files.iter().enumerate() {
        let home = packs.home(&f.path).unwrap_or_else(|| step("", &f.path));
        groups.entry(home.to_string()).or_default().push(i);
    }
    // Too few: split the largest group into its folders until the picture says something.
    let mut done: Vec<String> = vec![];
    while groups.len() < FEWEST {
        let lines = |v: &Vec<usize>| v.iter().filter(|i| code(&files[**i])).map(|i| files[*i].lines).sum::<u32>();
        let Some((name, _)) = groups
            .iter()
            .filter(|(k, v)| !done.contains(k) && v.iter().filter(|i| code(&files[**i])).count() >= 4)
            .max_by_key(|(_, v)| lines(v))
            .map(|(k, v)| (k.clone(), v.len()))
        else {
            break;
        };
        let Some(members) = groups.remove(&name) else { break };
        let base = dive(&name, &members, files);
        let mut kids: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for i in &members {
            let p = &files[*i].path;
            let k = if p.starts_with(&base) && code(&files[*i]) { step(&base, p) } else { name.as_str() };
            kids.entry(k.to_string()).or_default().push(*i);
        }
        if kids.len() < 2 {
            done.push(name.clone());
            groups.insert(name, members);
            continue;
        }
        for (k, v) in kids {
            if k == base || k == name {
                done.push(k.clone());
            }
            groups.entry(k).or_default().extend(v);
        }
    }
    // Too many: fold the smallest ones into the folder above.
    while groups.len() > MOST {
        let Some(small) = groups
            .iter()
            .filter(|(k, _)| !k.is_empty())
            .min_by_key(|(_, v)| v.iter().map(|i| files[*i].lines + 5).sum::<u32>())
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        let v = groups.remove(&small).unwrap_or_default();
        groups.entry(dir_of(&small).to_string()).or_default().extend(v);
    }
    groups.into_iter().filter(|(_, v)| !v.is_empty()).collect()
}

/// Importance of each file: a file matters when files that matter use it.
pub fn rank(files: &[FileNode], links: &[Link]) -> Vec<f32> {
    let n = files.len().max(1);
    let mut out = vec![0f32; n];
    links.iter().for_each(|l| out[l.from] += l.weight as f32);
    let mut r = vec![1.0 / n as f32; n];
    for _ in 0..30 {
        let mut next = vec![0.15 / n as f32; n];
        let mut loose = 0.0;
        for (i, w) in out.iter().enumerate() {
            if *w == 0.0 {
                loose += r[i];
            }
        }
        for l in links {
            next[l.to] += 0.85 * r[l.from] * l.weight as f32 / out[l.from];
        }
        next.iter_mut().for_each(|x| *x += 0.85 * loose / n as f32);
        r = next;
    }
    let max = r.iter().copied().fold(f32::MIN_POSITIVE, f32::max);
    r.iter_mut().zip(files).for_each(|(x, f)| {
        *x /= max;
        // Entry points are where reading starts, though nothing uses them.
        if f.entry {
            *x = x.max(0.45);
        }
        if !code(f) {
            *x *= 0.2;
        }
    });
    r
}

pub fn build(files: &mut [FileNode], links: &[Link], packs: &Packages) -> (Vec<Part>, Vec<PartLink>) {
    let groups = group(files, packs);
    let mut parts: Vec<Part> = vec![];
    for (dir, mut members) in groups {
        members.sort_by(|a, b| files[*b].rank.total_cmp(&files[*a].rank).then(files[*a].path.cmp(&files[*b].path)));
        let id = parts.len();
        members.iter().for_each(|i| files[*i].part = id);
        let lines = members.iter().map(|i| files[*i].lines).sum();
        let coded: Vec<usize> = members.iter().copied().filter(|i| code(&files[*i])).collect();
        let name = match dir.rsplit('/').find(|s| !matches!(*s, "src" | "")) {
            Some(n) if dir.ends_with("/src") && !dir.contains("/src/") => format!("{n}/src"),
            Some(n) => n.to_string(),
            None if dir.is_empty() => "project root".into(),
            None => dir.clone(),
        };
        let kind = if members.iter().any(|i| files[*i].entry && !files[*i].path.contains("test")) {
            "program"
        } else if coded.is_empty() {
            "files"
        } else if dir.split('/').any(|s| matches!(s, "test" | "tests" | "e2e" | "__tests__" | "benches")) {
            "tests"
        } else {
            "library"
        };
        let root = ["src/lib.rs", "src/main.rs", "lib.rs", "main.rs", "index.ts", "__init__.py", "main.py", "App.tsx"];
        let about = packs.about.get(&dir).cloned().or_else(|| {
            let lead = root.iter().find_map(|r| members.iter().find(|i| files[**i].path == format!("{dir}/{r}")));
            lead.or(coded.first()).and_then(|i| files[*i].about.clone())
        });
        let mut names: Vec<(&str, f32)> = coded
            .iter()
            .flat_map(|i| {
                let f = &files[*i];
                f.symbols
                    .iter()
                    .filter(|s| {
                        s.public
                            && matches!(
                                s.kind.as_str(),
                                "struct" | "class" | "trait" | "enum" | "interface" | "function"
                            )
                    })
                    .map(|s| (s.name.as_str(), f.rank + if s.kind == "function" { 0.0 } else { 0.1 }))
            })
            .collect();
        names.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut top: Vec<String> = vec![];
        for (n, _) in names {
            if top.len() < 5 && !top.iter().any(|t| t == n) && n.len() > 2 {
                top.push(n.to_string());
            }
        }
        parts.push(Part { id, name, dir, kind: kind.into(), about, files: members, lines, rank: 0.0, holds: top });
    }
    // Two parts with one name are told apart by the folder above them.
    let mut seen: HashMap<String, usize> = HashMap::new();
    parts.iter().for_each(|p| *seen.entry(p.name.clone()).or_default() += 1);
    for p in &mut parts {
        if seen[&p.name] > 1 {
            let up: Vec<&str> = p.dir.rsplit('/').take(2).collect();
            p.name = up.into_iter().rev().collect::<Vec<_>>().join("/");
        }
    }
    let mut between: BTreeMap<(usize, usize), PartLink> = BTreeMap::new();
    for l in links {
        let (a, b) = (files[l.from].part, files[l.to].part);
        if a == b {
            continue;
        }
        let e = between.entry((a, b)).or_insert(PartLink {
            from: a,
            to: b,
            weight: 0,
            files: 0,
            proof: Proof::Inferred,
            example: (l.from, l.to, l.line),
        });
        e.weight += l.weight;
        e.files += 1;
        if l.proof == Proof::Stated && e.proof == Proof::Inferred {
            e.proof = Proof::Stated;
            e.example = (l.from, l.to, l.line);
        }
    }
    // A guess that rests on one shared word is noise.
    let between: Vec<PartLink> = between.into_values().filter(|l| l.proof == Proof::Stated || l.weight >= 3).collect();
    for p in &mut parts {
        p.rank = p.files.iter().map(|i| files[*i].rank).fold(0.0, f32::max);
    }
    (parts, between)
}
