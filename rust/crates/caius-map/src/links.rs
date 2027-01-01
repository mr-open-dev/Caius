//! Turns import statements into links between files of the project.

use crate::{FileNode, Lang, Link, Proof, SourceFile, scan::Parsed};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Names the project gives to its own packages: `caius_store` -> `rust/crates/caius-store`.
#[derive(Default)]
pub struct Packages {
    /// (name as written in code, folder, language)
    pub list: Vec<(String, String, Lang)>,
    pub about: HashMap<String, String>,
    /// Folder of a package to the text of its manifest, which names what it may use.
    manifests: HashMap<String, String>,
}

fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |x| x.0)
}

fn toml_value<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut here = false;
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') {
            here = l == section;
        } else if here
            && let Some((k, v)) = l.split_once('=')
            && k.trim() == key
        {
            return Some(v.trim().trim_matches(['"', '\'']));
        }
    }
    None
}

impl Packages {
    pub fn read(files: &[SourceFile]) -> Self {
        let mut p = Packages::default();
        for f in files {
            let (dir, name) = f.path.rsplit_once('/').unwrap_or(("", &f.path));
            if matches!(name, "Cargo.toml" | "package.json" | "pyproject.toml") {
                p.manifests.insert(dir.to_string(), f.text.replace('-', "_"));
            }
            let mut add = |n: &str, lang, about: Option<&str>| {
                if let Some(a) = about.filter(|a| a.len() > 8) {
                    p.about.insert(dir.to_string(), crate::clip(a, 160).to_string());
                }
                p.list.push((n.to_string(), dir.to_string(), lang));
            };
            match name {
                "Cargo.toml" => {
                    if let Some(n) = toml_value(&f.text, "[package]", "name") {
                        add(&n.replace('-', "_"), Lang::Rust, toml_value(&f.text, "[package]", "description"));
                    }
                }
                "package.json" => {
                    let v: serde_json::Value = serde_json::from_str(&f.text).unwrap_or_default();
                    add(v["name"].as_str().unwrap_or(""), Lang::Script, v["description"].as_str());
                }
                "go.mod" => {
                    if let Some(m) = f.text.lines().find_map(|l| l.strip_prefix("module ")) {
                        add(m.trim(), Lang::Go, None);
                    }
                }
                "pyproject.toml" => {
                    let n = toml_value(&f.text, "[project]", "name").or(toml_value(&f.text, "[tool.poetry]", "name"));
                    add(
                        &n.unwrap_or("").replace('-', "_"),
                        Lang::Python,
                        toml_value(&f.text, "[project]", "description"),
                    );
                }
                "setup.py" => add("", Lang::Python, None),
                _ => {}
            }
        }
        // The deepest folder wins when packages are nested.
        p.list.sort_by_key(|(_, d, _)| std::cmp::Reverse(d.len()));
        p
    }

    /// A package can only use what its manifest names. This keeps a shared word from inventing a link.
    fn may_use(&self, from: &str, to: &str) -> bool {
        let (a, b) = (self.home(from), self.home(to));
        if a == b {
            return true;
        }
        let name = self.list.iter().find(|(_, d, _)| Some(d.as_str()) == b).map(|x| x.0.replace('-', "_"));
        match (a.and_then(|a| self.manifests.get(a)), name) {
            (Some(text), Some(name)) => !name.is_empty() && text.contains(&name),
            _ => false,
        }
    }

    /// The package folder a file belongs to.
    pub fn home(&self, path: &str) -> Option<&str> {
        self.list
            .iter()
            .map(|(_, d, _)| d.as_str())
            .find(|d| !d.is_empty() && path.strip_prefix(*d).is_some_and(|r| r.starts_with('/')))
    }
}

/// `a/b/../c` to `a/c`.
fn normal(path: &str) -> String {
    let mut out: Vec<&str> = vec![];
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    out.join("/")
}

struct Finder<'a> {
    at: HashMap<&'a str, usize>,
    /// File name without extension to the files that have it.
    stems: HashMap<&'a str, Vec<usize>>,
    files: &'a [FileNode],
    packs: &'a Packages,
    /// Symbol name to the files that declare it.
    names: HashMap<&'a str, Vec<usize>>,
}

impl Finder<'_> {
    fn first(&self, tries: impl IntoIterator<Item = String>) -> Option<usize> {
        tries.into_iter().find_map(|t| self.at.get(normal(&t).as_str()).copied())
    }

    fn rust_module(&self, src: &str, segs: &[&str]) -> Option<usize> {
        // Follow the path as far as it names files; the rest are items inside the last one.
        let mut best = None;
        let mut dir = src.to_string();
        for s in segs {
            match self.first([format!("{dir}/{s}.rs"), format!("{dir}/{s}/mod.rs")]) {
                Some(i) => best = Some(i),
                None => break,
            }
            dir = format!("{dir}/{s}");
        }
        best
    }

    fn rust(&self, from: usize, spec: &str) -> Option<usize> {
        let path = self.files[from].path.as_str();
        let dir = dir_of(path);
        let file = path.rsplit('/').next().unwrap_or("");
        let is_root = matches!(file, "lib.rs" | "main.rs" | "mod.rs");
        let own = if is_root { dir.to_string() } else { path.trim_end_matches(".rs").to_string() };
        if let Some(m) = spec.strip_prefix("mod ") {
            return self.first([format!("{own}/{m}.rs"), format!("{own}/{m}/mod.rs"), format!("{dir}/{m}.rs")]);
        }
        let segs: Vec<&str> = spec.split("::").map(str::trim).filter(|s| !s.is_empty()).collect();
        let (first, rest) = segs.split_first()?;
        let home = self.packs.home(path).unwrap_or("");
        let src = |home: &str| normal(&format!("{home}/src"));
        let (base, rest, root) = match *first {
            "crate" => (src(home), rest, home.to_string()),
            "self" => (own, rest, home.to_string()),
            "super" => {
                let ups = segs.iter().take_while(|s| **s == "super").count();
                let mut d = own;
                for _ in 0..ups {
                    d = dir_of(&d).to_string();
                }
                (d, &segs[ups..], home.to_string())
            }
            name => {
                if let Some((_, d, _)) = self.packs.list.iter().find(|(n, _, l)| *l == Lang::Rust && n == name) {
                    (src(d), rest, d.clone())
                } else {
                    // `use shell::parse` next to `mod shell;`
                    return self.rust_module(&own, &segs);
                }
            }
        };
        self.rust_module(&base, rest).or_else(|| self.item_in(rest.last().copied(), &root)).or_else(|| {
            self.first([
                format!("{base}/lib.rs"),
                format!("{base}/main.rs"),
                format!("{base}.rs"),
                format!("{base}/mod.rs"),
            ])
        })
    }

    /// The file under `dir` that declares `name`.
    fn item_in(&self, name: Option<&str>, dir: &str) -> Option<usize> {
        let hits = self.names.get(name?)?;
        let mut inside = hits.iter().filter(|i| self.files[**i].path.starts_with(&format!("{dir}/")));
        let one = inside.next()?;
        inside.next().is_none().then_some(*one)
    }

    fn script(&self, from: usize, spec: &str) -> Option<usize> {
        let path = &self.files[from].path;
        let spec = spec.split(['?', '#']).next().unwrap_or(spec);
        let base = if spec.starts_with('.') {
            format!("{}/{spec}", dir_of(path))
        } else if let Some(r) =
            spec.strip_prefix("@/").or_else(|| spec.strip_prefix("~/")).or_else(|| spec.strip_prefix('/'))
        {
            let home = self.packs.home(path).unwrap_or("");
            let with_src = format!("{home}/src/{r}");
            return self.script_file(&with_src).or_else(|| self.script_file(&format!("{home}/{r}")));
        } else {
            let (_, d, _) = self.packs.list.iter().find(|(n, _, l)| {
                *l == Lang::Script
                    && !n.is_empty()
                    && (spec == n || spec.strip_prefix(n.as_str()).is_some_and(|r| r.starts_with('/')))
            })?;
            return self.script_file(&format!("{d}/src/index")).or_else(|| self.script_file(&format!("{d}/index")));
        };
        self.script_file(&base)
    }

    fn script_file(&self, base: &str) -> Option<usize> {
        let bare = base.strip_suffix(".js").or_else(|| base.strip_suffix(".mjs")).or_else(|| base.strip_suffix(".jsx"));
        let mut tries = vec![base.to_string()];
        for b in [Some(base), bare].into_iter().flatten() {
            tries.extend(["ts", "tsx", "js", "jsx", "mjs", "vue", "svelte", "css", "d.ts"].map(|e| format!("{b}.{e}")));
            tries.extend(["ts", "tsx", "js", "jsx", "mjs"].map(|e| format!("{b}/index.{e}")));
        }
        self.first(tries)
    }

    fn python(&self, from: usize, spec: &str) -> Option<usize> {
        let path = &self.files[from].path;
        let dots = spec.chars().take_while(|c| *c == '.').count();
        let rest = spec[dots..].replace('.', "/");
        let mut roots = vec![];
        if dots > 0 {
            let mut d = dir_of(path).to_string();
            for _ in 1..dots {
                d = dir_of(&d).to_string();
            }
            roots.push(d);
        } else {
            let mut d = dir_of(path);
            loop {
                roots.push(d.to_string());
                roots.push(format!("{d}/src"));
                if d.is_empty() {
                    break;
                }
                d = dir_of(d);
            }
        }
        roots.iter().find_map(|r| self.first([format!("{r}/{rest}.py"), format!("{r}/{rest}/__init__.py")]))
    }

    /// Languages whose imports name a class or a header: match the end of the path.
    fn by_tail(&self, from: usize, spec: &str) -> Option<usize> {
        let spec = spec.trim_end_matches(".*").replace("\\", "/");
        if let Some(i) = self.first([format!("{}/{spec}", dir_of(&self.files[from].path)), spec.clone()]) {
            return Some(i);
        }
        let tail = if spec.contains('/') { spec.clone() } else { spec.replace('.', "/") };
        let stem = tail.rsplit('/').next()?;
        let stem = if spec.contains('/') { stem.split('.').next()? } else { stem };
        let want = tail.rsplit_once('.').filter(|_| spec.contains('/')).map_or(tail.as_str(), |x| x.0);
        self.stems.get(stem)?.iter().copied().find(|i| {
            let p = &self.files[*i].path;
            let p = p.rsplit_once('.').map_or(p.as_str(), |x| x.0);
            *i != from && (p == want || p.ends_with(&format!("/{want}")))
        })
    }

    fn go(&self, spec: &str) -> Vec<usize> {
        let Some((n, d, _)) = self.packs.list.iter().find(|(n, _, l)| *l == Lang::Go && spec.starts_with(n.as_str()))
        else {
            return vec![];
        };
        let dir = normal(&format!("{d}/{}", &spec[n.len()..]));
        let pick = self
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| dir_of(&f.path) == dir && f.lang == Lang::Go && !f.path.ends_with("_test.go"));
        pick.map(|(i, _)| i).take(12).collect()
    }
}

/// Words that name half the world. A link needs more than these.
const COMMON: &[&str] = &[
    "Error", "Result", "Config", "State", "Event", "Item", "Kind", "Node", "Data", "Value", "Options", "Request",
    "Response", "Session", "Message", "Context", "Handler", "render", "update", "default", "Props", "Self", "String",
];

fn telling(name: &str) -> bool {
    let camel = name.starts_with(|c: char| c.is_uppercase()) && name.chars().any(char::is_lowercase);
    !COMMON.contains(&name) && (camel && name.len() >= 6 || name.contains('_') && name.len() >= 8)
}

pub fn find(files: &[FileNode], parsed: &[Parsed], packs: &Packages) -> Vec<Link> {
    let mut f = Finder { at: HashMap::new(), stems: HashMap::new(), files, packs, names: HashMap::new() };
    for (i, n) in files.iter().enumerate() {
        f.at.insert(&n.path, i);
        let name = n.path.rsplit('/').next().unwrap_or(&n.path);
        f.stems.entry(name.split('.').next().unwrap_or(name)).or_default().push(i);
        for s in &n.symbols {
            let v = f.names.entry(&s.name).or_default();
            if v.last() != Some(&i) {
                v.push(i);
            }
        }
    }
    let mut out: BTreeMap<(usize, usize), Link> = BTreeMap::new();
    let mut add = |from: usize, to: usize, weight: u32, proof: Proof, line: u32| {
        if from == to {
            return;
        }
        let e = out.entry((from, to)).or_insert(Link { from, to, weight: 0, proof, line });
        e.weight = (e.weight + weight).min(40);
        if proof == Proof::Stated && e.proof == Proof::Inferred {
            e.proof = proof;
            e.line = line;
        }
    };
    let rust_names: HashSet<&str> = packs.list.iter().filter(|p| p.2 == Lang::Rust).map(|p| p.0.as_str()).collect();
    for (i, p) in parsed.iter().enumerate() {
        let lang = files[i].lang;
        for (spec, line) in &p.imports {
            match lang {
                Lang::Go => f.go(spec).into_iter().for_each(|t| add(i, t, 1, Proof::Stated, *line)),
                _ => {
                    let hit = match lang {
                        Lang::Rust => f.rust(i, spec),
                        Lang::Script | Lang::Html | Lang::Css => f
                            .script(i, spec)
                            .or_else(|| (!spec.starts_with('.')).then(|| f.script(i, &format!("./{spec}"))).flatten()),
                        Lang::Python => f.python(i, spec),
                        _ => f.by_tail(i, spec),
                    };
                    if let Some(t) = hit {
                        add(i, t, 3, Proof::Stated, *line);
                    }
                }
            }
        }
        // Names that only one other file declares, and full paths such as `caius_store::Store`.
        for (w, n) in &p.words {
            if lang == Lang::Rust && rust_names.contains(w.as_str()) {
                if let Some(t) = f.rust(i, w) {
                    add(i, t, (*n).min(4), Proof::Stated, 0);
                }
                continue;
            }
            if !telling(w) {
                continue;
            }
            if let Some([only]) = f.names.get(w.as_str()).map(Vec::as_slice)
                && files[*only].lang == lang
                && *only != i
                && packs.may_use(&files[i].path, &files[*only].path)
            {
                add(i, *only, (*n).min(4), Proof::Inferred, 0);
            }
        }
    }
    out.into_values().collect()
}
