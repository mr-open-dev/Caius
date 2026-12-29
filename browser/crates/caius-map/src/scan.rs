//! Finds declarations and imports in source text. No parser generators and no C code, so the same
//! scanner runs on the desktop and in WebAssembly. Comments and string contents are blanked first,
//! which keeps a `fn` inside a comment from turning into a symbol.

use crate::{Lang, Symbol};
use std::collections::HashMap;

/// Everything the map needs to know about one file.
#[derive(Debug, Clone, Default)]
pub struct Parsed {
    pub symbols: Vec<Symbol>,
    /// Raw import targets with the line they stand on.
    pub imports: Vec<(String, u32)>,
    /// How often each longer identifier appears.
    pub words: HashMap<String, u32>,
    /// First sentence of the comment at the top of the file.
    pub about: Option<String>,
    pub has_main: bool,
}

pub fn language(path: &str) -> Lang {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    match ext {
        "rs" => Lang::Rust,
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" | "vue" | "svelte" => Lang::Script,
        "py" | "pyi" => Lang::Python,
        "go" => Lang::Go,
        "java" | "kt" | "kts" | "scala" | "cs" | "swift" | "dart" | "groovy" => Lang::Classy,
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "m" | "mm" => Lang::C,
        "rb" => Lang::Ruby,
        "php" => Lang::Php,
        "sh" | "bash" | "zsh" => Lang::Shell,
        "html" | "htm" => Lang::Html,
        "css" | "scss" | "less" => Lang::Css,
        "sql" => Lang::Sql,
        "md" | "mdx" | "txt" | "rst" => Lang::Text,
        "toml" | "json" | "yaml" | "yml" | "xml" | "ini" | "lock" | "gradle" | "properties" => Lang::Config,
        _ if matches!(name, "Dockerfile" | "Makefile" | "Justfile") => Lang::Config,
        _ => Lang::Other,
    }
}

fn blank(out: &mut String, c: char) {
    if c == '\n' {
        out.push('\n');
    } else {
        // Same byte length, so offsets in the blanked text are offsets in the original.
        out.extend(std::iter::repeat_n(' ', c.len_utf8()));
    }
}

/// The text with comments and string contents replaced by spaces. Byte offsets do not move.
pub fn blank_noise(text: &str, lang: Lang) -> String {
    let hash = matches!(lang, Lang::Python | Lang::Ruby | Lang::Shell | Lang::Config | Lang::Php);
    let slash = matches!(lang, Lang::Rust | Lang::Script | Lang::Go | Lang::Classy | Lang::C | Lang::Php | Lang::Css);
    let mut out = String::with_capacity(text.len());
    let b: Vec<char> = text.chars().collect();
    let at = |i: usize| b.get(i).copied().unwrap_or('\0');
    let mut i = 0;
    while i < b.len() {
        let (c, n) = (b[i], at(i + 1));
        if (slash && c == '/' && n == '/') || (hash && c == '#') || (lang == Lang::Sql && c == '-' && n == '-') {
            while i < b.len() && b[i] != '\n' {
                blank(&mut out, b[i]);
                i += 1;
            }
        } else if slash && c == '/' && n == '*' {
            let mut depth = 0;
            while i < b.len() {
                if b[i] == '/' && at(i + 1) == '*' && (depth == 0 || lang == Lang::Rust) {
                    depth += 1;
                    out.push_str("  ");
                    i += 2;
                } else if b[i] == '*' && at(i + 1) == '/' {
                    depth -= 1;
                    out.push_str("  ");
                    i += 2;
                    if depth <= 0 {
                        break;
                    }
                } else {
                    blank(&mut out, b[i]);
                    i += 1;
                }
            }
        } else if lang == Lang::Python && (c == '"' || c == '\'') && n == c && at(i + 2) == c {
            out.push_str("   ");
            i += 3;
            while i < b.len() && !(b[i] == c && at(i + 1) == c && at(i + 2) == c) {
                blank(&mut out, b[i]);
                i += 1;
            }
            for _ in 0..3.min(b.len() - i) {
                out.push(' ');
                i += 1;
            }
        } else if lang == Lang::Rust && c == 'r' && (n == '"' || n == '#') && !prev_is_word(&out) {
            // r"..." and r#"..."#
            let mut k = i + 1;
            while at(k) == '#' {
                k += 1;
            }
            if at(k) != '"' {
                out.push(c);
                i += 1;
                continue;
            }
            let hashes = k - i - 1;
            for x in &b[i..=k] {
                blank(&mut out, *x);
            }
            i = k + 1;
            while i < b.len() {
                if b[i] == '"' && (1..=hashes).all(|h| at(i + h) == '#') {
                    for _ in 0..=hashes {
                        out.push(' ');
                    }
                    i += hashes + 1;
                    break;
                }
                blank(&mut out, b[i]);
                i += 1;
            }
        } else if c == '\'' && lang == Lang::Rust {
            // A lifetime ('a) or a character ('x', '\n').
            let end = if n == '\\' { (i + 2..i + 12).find(|k| at(*k) == '\'' && *k > i + 2) } else { Some(i + 2) };
            match end {
                Some(e) if at(e) == '\'' => {
                    for x in &b[i..=e] {
                        blank(&mut out, *x);
                    }
                    i = e + 1;
                }
                _ => {
                    out.push(c);
                    i += 1;
                }
            }
        } else if c == '"' || c == '`' && matches!(lang, Lang::Script | Lang::Go) || c == '\'' && lang != Lang::Text {
            if matches!(lang, Lang::Text | Lang::Html | Lang::Config) {
                out.push(c);
                i += 1;
                continue;
            }
            out.push(c);
            i += 1;
            while i < b.len() && b[i] != c {
                if b[i] == '\\' && i + 1 < b.len() {
                    blank(&mut out, b[i]);
                    i += 1;
                } else if b[i] == '\n' && c != '`' && lang != Lang::Rust {
                    break; // An unclosed quote ends with its line.
                }
                blank(&mut out, b[i]);
                i += 1;
            }
            if i < b.len() && b[i] == c {
                out.push(c);
                i += 1;
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

fn prev_is_word(out: &str) -> bool {
    out.chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_')
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Splits a line into identifiers and single punctuation marks.
fn tokens(line: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut start = None;
    for (i, c) in line.char_indices() {
        if is_word(c) {
            start.get_or_insert(i);
        } else {
            if let Some(s) = start.take() {
                out.push(&line[s..i]);
            }
            if !c.is_whitespace() {
                out.push(&line[i..i + c.len_utf8()]);
            }
        }
    }
    if let Some(s) = start {
        out.push(&line[s..]);
    }
    out
}

const SKIP: &[&str] = &[
    "pub",
    "export",
    "default",
    "async",
    "unsafe",
    "extern",
    "declare",
    "abstract",
    "final",
    "static",
    "public",
    "private",
    "protected",
    "internal",
    "open",
    "override",
    "sealed",
    "data",
    "inline",
    "virtual",
    "suspend",
    "partial",
    "readonly",
    "mutating",
    "lateinit",
    "tailrec",
    "operator",
    "external",
    "fileprivate",
    "const",
    "actual",
    "expect",
    "native",
    "synchronized",
    "crate",
    "in",
    "super",
    "(",
    ")",
    "C",
];

/// (keyword, what it declares) for each language.
fn keywords(lang: Lang) -> &'static [(&'static str, &'static str)] {
    match lang {
        Lang::Rust => &[
            ("fn", "function"),
            ("struct", "struct"),
            ("enum", "enum"),
            ("trait", "trait"),
            ("type", "type"),
            ("union", "struct"),
            ("macro_rules", "macro"),
        ],
        Lang::Script => &[
            ("function", "function"),
            ("class", "class"),
            ("interface", "interface"),
            ("type", "type"),
            ("enum", "enum"),
            ("namespace", "module"),
        ],
        Lang::Python => &[("def", "function"), ("class", "class")],
        Lang::Go => &[("func", "function"), ("type", "type")],
        Lang::Classy => &[
            ("class", "class"),
            ("interface", "interface"),
            ("enum", "enum"),
            ("record", "class"),
            ("object", "class"),
            ("struct", "struct"),
            ("protocol", "interface"),
            ("trait", "trait"),
            ("extension", "class"),
            ("mixin", "class"),
            ("fun", "function"),
            ("func", "function"),
            ("def", "function"),
        ],
        Lang::C => &[("struct", "struct"), ("class", "class"), ("enum", "enum"), ("union", "struct")],
        Lang::Ruby => &[("def", "function"), ("class", "class"), ("module", "module")],
        Lang::Php => &[("function", "function"), ("class", "class"), ("interface", "interface"), ("trait", "trait")],
        Lang::Shell => &[("function", "function")],
        _ => &[],
    }
}

const NOT_FUNCTIONS: &[&str] = &[
    "if",
    "for",
    "while",
    "switch",
    "catch",
    "return",
    "sizeof",
    "new",
    "else",
    "do",
    "function",
    "match",
    "with",
    "throw",
    "await",
    "super",
    "this",
    "constructor",
    "typeof",
    "case",
    "when",
    "using",
    "lock",
    "foreach",
    "assert",
];

/// `name(...) {` without a keyword: C functions, Java and script methods.
fn bare_function<'a>(toks: &[&'a str], line: &str, lang: Lang, depth: i32) -> Option<&'a str> {
    let open = toks.iter().position(|t| *t == "(")?;
    let name = *toks.get(open.checked_sub(1)?)?;
    if !name.chars().all(is_word) || name.starts_with(|c: char| c.is_ascii_digit()) || NOT_FUNCTIONS.contains(&name) {
        return None;
    }
    let before = &toks[..open - 1];
    if before.iter().any(|t| matches!(*t, "=" | "." | "return" | "new" | "(" | "," | "?" | "!" | "#" | "@" | "+")) {
        return None;
    }
    let ends_open = line.trim_end().ends_with('{') || line.trim_end().ends_with(')');
    match lang {
        Lang::C => (depth == 0 && !before.is_empty() && ends_open && !line.trim_end().ends_with(';')).then_some(name),
        Lang::Classy => (depth >= 1 && !before.is_empty() && line.trim_end().ends_with('{')).then_some(name),
        Lang::Script => {
            (depth == 1 && line.trim_end().ends_with('{') && before.iter().all(|t| SKIP.contains(t))).then_some(name)
        }
        Lang::Shell => (depth == 0 && toks.get(open + 1) == Some(&")")).then_some(name),
        _ => None,
    }
}

fn quoted(s: &str) -> Option<&str> {
    let i = s.find(['"', '\'', '`'])?;
    let q = s[i..].chars().next()?;
    let rest = &s[i + 1..];
    Some(&rest[..rest.find(q)?])
}

/// `a::{b, c::{d, e}}` to `a::b`, `a::c::d`, `a::c::e`.
pub fn expand_use(path: &str) -> Vec<String> {
    let mut out = vec![];
    let p: String = path.split_whitespace().collect::<Vec<_>>().join(" ");
    fn go(prefix: &str, s: &str, out: &mut Vec<String>, depth: u8) {
        if depth > 12 {
            return;
        }
        let mut level = 0;
        let mut start = 0;
        let mut parts = vec![];
        for (i, c) in s.char_indices() {
            match c {
                '{' => level += 1,
                '}' => level -= 1,
                ',' if level == 0 => {
                    parts.push(&s[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        parts.push(&s[start..]);
        for part in parts.into_iter().map(str::trim).filter(|p| !p.is_empty()) {
            if let Some((head, rest)) = part.split_once('{') {
                go(&format!("{prefix}{}", head.trim()), rest.trim_end().trim_end_matches('}'), out, depth + 1);
            } else {
                let name = part.split(" as ").next().unwrap_or(part).trim();
                let full = format!("{prefix}{name}");
                out.push(full.trim_end_matches("::self").to_string());
            }
        }
    }
    go("", &p, &mut out, 0);
    out
}

fn first_comment(text: &str, lang: Lang) -> Option<String> {
    let mut words = String::new();
    let mut in_doc = false;
    for l in text.lines().take(40) {
        let l = l.trim();
        if l.starts_with("#!") || l.is_empty() && words.is_empty() || l.starts_with("#[") || l.starts_with("#pragma") {
            continue;
        }
        if words.is_empty() && matches!(l, "\"use client\";" | "\"use strict\";" | "'use strict';" | "'use client';") {
            continue;
        }
        let body = if lang == Lang::Python && (l.starts_with("\"\"\"") || in_doc) {
            let end = l.len() > 3 && l.ends_with("\"\"\"") || in_doc && l.ends_with("\"\"\"");
            in_doc = !end;
            Some(l.trim_matches('"'))
        } else if let Some(r) = ["//!", "///", "//", "/**", "/*", "*", "--"]
            .iter()
            .find_map(|p| l.strip_prefix(p).filter(|_| !matches!(lang, Lang::Python | Lang::Shell)))
        {
            Some(r.trim_end_matches("*/"))
        } else if matches!(lang, Lang::Python | Lang::Shell | Lang::Ruby) {
            l.strip_prefix('#')
        } else {
            None
        };
        let Some(b) = body.map(str::trim) else { break };
        if b.starts_with("eslint") || b.starts_with("@") || b.to_lowercase().contains("copyright") {
            continue;
        }
        if b.is_empty() && !words.is_empty() {
            break;
        }
        if !words.is_empty() {
            words.push(' ');
        }
        words.push_str(b);
        if words.len() > 240 || b.ends_with('.') {
            break;
        }
    }
    let one = words.split(". ").next().unwrap_or("").trim().trim_end_matches('.');
    (one.len() > 8).then(|| crate::clip(one, 160).to_string())
}

pub fn parse(path: &str, text: &str, lang: Lang) -> Parsed {
    let mut out = Parsed { about: first_comment(text, lang), ..Default::default() };
    if matches!(lang, Lang::Config | Lang::Text | Lang::Other) {
        out.about = None;
        return out;
    }
    let clean = blank_noise(text, lang);
    let keys = keywords(lang);
    let mut depth = 0i32;
    // The type whose methods we are in, with the depth it was opened at.
    let mut owner: Vec<(String, i32)> = vec![];
    // A test module at the end of a Rust file is not part of the outline.
    let mut skip_from: Option<i32> = None;
    let mut test_next = false;
    let mut pending: Option<(String, u32)> = None;
    let mut offset = 0;
    for (n, line) in clean.split('\n').enumerate() {
        let raw = text.get(offset..offset + line.len()).unwrap_or("");
        offset += line.len() + 1;
        let no = n as u32 + 1;
        let t = line.trim();
        let before = depth;
        for c in line.chars() {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
        }
        if skip_from.is_some_and(|d| before > d) {
            if depth <= skip_from.unwrap_or(0) {
                skip_from = None;
            }
            continue;
        }
        while owner.last().is_some_and(|(_, d)| before <= *d && !t.is_empty()) {
            owner.pop();
        }
        // A `use` or `import` that runs over several lines.
        if let Some((mut acc, at)) = pending.take() {
            acc.push(' ');
            acc.push_str(if lang == Lang::Rust { t } else { raw.trim() });
            let done = match lang {
                Lang::Rust => t.contains(';'),
                Lang::Go => t.starts_with(')'),
                _ => quoted(&acc).is_some() || t.contains(';'),
            };
            if !done {
                if acc.len() < 4000 {
                    pending = Some((acc, at));
                }
                continue;
            }
            match lang {
                Lang::Rust => {
                    out.imports.extend(expand_use(acc.trim_end_matches(';')).into_iter().map(|p| (p, at)));
                }
                Lang::Go => {
                    out.imports.extend(acc.split('"').skip(1).step_by(2).map(|p| (p.to_string(), at)));
                }
                _ => out.imports.extend(quoted(&acc).map(|p| (p.to_string(), at))),
            }
            continue;
        }
        if t.is_empty() {
            continue;
        }
        let toks = tokens(line);
        match lang {
            Lang::Rust => {
                if t.starts_with("#[cfg(test)]") {
                    test_next = true;
                    continue;
                }
                let body = t
                    .strip_prefix("pub ")
                    .or_else(|| t.split_once(") ").filter(|(h, _)| h.starts_with("pub(")).map(|x| x.1))
                    .unwrap_or(t);
                if test_next && body.starts_with("mod ") {
                    test_next = false;
                    if depth > before {
                        skip_from = Some(before);
                    }
                    continue;
                }
                test_next = false;
                if let Some(u) = body.strip_prefix("use ") {
                    if u.contains(';') {
                        out.imports.extend(expand_use(u.trim_end_matches(';')).into_iter().map(|p| (p, no)));
                    } else {
                        pending = Some((u.to_string(), no));
                    }
                    continue;
                }
                if let Some(m) = body.strip_prefix("mod ").filter(|m| m.ends_with(';')) {
                    out.imports.push((format!("mod {}", m.trim_end_matches(';').trim()), no));
                    continue;
                }
                if body.starts_with("impl") && body[4..].starts_with([' ', '<']) {
                    let who = body.split(" for ").last().unwrap_or(body);
                    let who = if body.contains(" for ") { who } else { body[4..].trim() };
                    let who = who.strip_prefix('<').and_then(|w| w.split_once('>')).map_or(who, |x| x.1);
                    let name = tokens(who).into_iter().find(|w| w.chars().all(is_word) && *w != "dyn").unwrap_or("");
                    owner.push((name.to_string(), before));
                    continue;
                }
            }
            Lang::Script => {
                let imp = t.starts_with("import ")
                    || t.starts_with("import{")
                    || t.starts_with("export ") && t.contains(" from ")
                    || t.starts_with("export {")
                    || t.starts_with("export *");
                if imp {
                    if let Some(q) = quoted(raw) {
                        out.imports.push((q.to_string(), no));
                        continue;
                    } else if t.starts_with("import ") && !t.contains(';')
                        || t.starts_with("export {") && !t.contains('}')
                    {
                        pending = Some((raw.trim().to_string(), no));
                        continue;
                    }
                }
                for call in ["require(", "import("] {
                    if let Some(i) = line.find(call)
                        && let Some(q) = raw.get(i..).and_then(quoted)
                    {
                        out.imports.push((q.to_string(), no));
                    }
                }
                // const name = (...) => and const Name = function
                if let Some(eq) = toks.iter().position(|t| *t == "=")
                    && depth <= 1 + (depth - before).max(0)
                    && before == 0
                {
                    let named =
                        toks.iter().position(|t| matches!(*t, "const" | "let" | "var")).and_then(|i| toks.get(i + 1));
                    let right = &toks[eq + 1..];
                    let arrow =
                        right.windows(2).any(|w| w == ["=", ">"]) || t.ends_with('(') || right.first() == Some(&"(");
                    if let Some(name) = named.filter(|n| n.chars().all(is_word))
                        && (arrow || right.iter().take(2).any(|t| *t == "function"))
                    {
                        push(&mut out, name, "function", no, raw, toks.contains(&"export"), None);
                        continue;
                    }
                }
            }
            Lang::Python => {
                if let Some(m) = t.strip_prefix("from ") {
                    let (from, what) = m.split_once(" import ").unwrap_or((m, ""));
                    let from = from.trim();
                    out.imports.push((from.to_string(), no));
                    for w in
                        what.trim_matches(['(', ')']).split(',').map(str::trim).filter(|w| !w.is_empty() && *w != "*")
                    {
                        let w = w.split(" as ").next().unwrap_or(w);
                        out.imports.push((format!("{from}{}{w}", if from.ends_with('.') { "" } else { "." }), no));
                    }
                    continue;
                }
                if let Some(m) = t.strip_prefix("import ") {
                    out.imports
                        .extend(m.split(',').map(|x| (x.trim().split(' ').next().unwrap_or("").to_string(), no)));
                    continue;
                }
                if raw.trim_start().starts_with("if __name__") {
                    out.has_main = true;
                }
            }
            Lang::Go => {
                if t.starts_with("import (") {
                    pending = Some((String::new(), no));
                    continue;
                }
                if t.starts_with("import ") {
                    out.imports.extend(quoted(raw).map(|p| (p.to_string(), no)));
                    continue;
                }
            }
            Lang::C => {
                if let Some(q) = raw.trim().strip_prefix("#include").and_then(quoted) {
                    out.imports.push((q.to_string(), no));
                    continue;
                }
            }
            Lang::Classy | Lang::Php => {
                if let Some(m) = t.strip_prefix("import ").or_else(|| t.strip_prefix("use ")) {
                    let m = quoted(raw).unwrap_or(m.trim_start_matches("static ").trim_end_matches(';').trim());
                    out.imports.push((m.to_string(), no));
                    continue;
                }
            }
            Lang::Ruby => {
                if t.starts_with("require") {
                    out.imports.extend(quoted(raw).map(|p| (p.to_string(), no)));
                    continue;
                }
            }
            Lang::Html | Lang::Css => {
                for key in ["src=", "href=", "@import"] {
                    if let Some(q) = raw.find(key).and_then(|i| quoted(&raw[i..]))
                        && !q.contains("://")
                        && !q.starts_with(['#', 'd'])
                    {
                        out.imports.push((q.to_string(), no));
                    }
                }
                continue;
            }
            Lang::Shell => {
                if let Some(s) = t.strip_prefix("source ").or_else(|| t.strip_prefix(". ")) {
                    out.imports.push((s.trim().to_string(), no));
                }
            }
            Lang::Sql => {
                let up = t.to_uppercase();
                if up.starts_with("CREATE TABLE") || up.starts_with("CREATE VIRTUAL TABLE") {
                    let name = toks.iter().find(|w| {
                        w.chars().all(is_word)
                            && !["CREATE", "VIRTUAL", "TABLE", "IF", "NOT", "EXISTS"]
                                .contains(&w.to_uppercase().as_str())
                    });
                    if let Some(name) = name {
                        push(&mut out, name, "table", no, raw, true, None);
                    }
                }
                continue;
            }
            _ => {}
        }
        for w in &toks {
            if w.len() >= 4 && w.starts_with(|c: char| c.is_alphabetic() || c == '_') {
                *out.words.entry((*w).to_string()).or_default() += 1;
            }
        }
        // `keyword Name`, after any number of modifiers.
        let mut i = 0;
        while toks.get(i).is_some_and(|t| SKIP.contains(t)) {
            i += 1;
        }
        let public = match lang {
            Lang::Rust => toks.first() == Some(&"pub"),
            Lang::Script => toks.first() == Some(&"export"),
            Lang::Python | Lang::Ruby => !toks.get(i + 1).is_some_and(|n| n.starts_with('_')),
            Lang::Go => true,
            _ => !toks.contains(&"private"),
        };
        let declared = toks.get(i).and_then(|k| keys.iter().find(|(w, _)| w == k)).and_then(|(k, kind)| {
            let mut rest = toks[i + 1..].iter();
            if lang == Lang::Go && *k == "func" && toks.get(i + 1) == Some(&"(") {
                let recv = toks[i + 2..].iter().take_while(|t| **t != ")").filter(|t| t.chars().all(is_word)).last();
                let name = toks.iter().skip_while(|t| **t != ")").nth(1)?;
                return Some((*name, "method", recv.map(|r| r.to_string())));
            }
            let name = rest.find(|t| !matches!(**t, "*" | "!" | "<" | "class"))?;
            if !name.chars().all(is_word) || matches!(*name, "of" | "is" | "in") {
                return None;
            }
            if matches!(lang, Lang::C) && !t.ends_with('{') {
                return None;
            }
            if lang == Lang::Script && *k == "type" && !toks.contains(&"=") {
                return None;
            }
            let own = owner.last().map(|o| o.0.clone()).filter(|_| *kind == "function");
            Some((*name, if own.is_some() { "method" } else { kind }, own))
        });
        if let Some((name, kind, own)) = declared {
            let top = before <= 1 || lang == Lang::Python || own.is_some();
            if top {
                if name == "main" && kind == "function" && before == 0 {
                    out.has_main = true;
                }
                push(&mut out, name, kind, no, raw, public, own.as_deref());
            }
            if matches!(kind, "class" | "struct" | "interface" | "trait") && depth > before {
                owner.push((name.to_string(), before));
            }
        } else if lang == Lang::Python && !line.starts_with([' ', '\t']) && !owner.is_empty() {
            owner.clear();
        } else if let Some(name) = bare_function(&toks, line, lang, before) {
            let own = owner.last().map(|o| o.0.clone());
            if name == "main" {
                out.has_main = true;
            }
            push(&mut out, name, if own.is_some() { "method" } else { "function" }, no, raw, public, own.as_deref());
        }
    }
    if lang == Lang::Python {
        python_methods(&mut out, text);
    }
    if path.ends_with("src/main.rs") || path.ends_with("/main.go") {
        out.has_main = true;
    }
    out
}

/// Python marks blocks by indentation, so methods are found from the column of `def`.
fn python_methods(out: &mut Parsed, text: &str) {
    let lines: Vec<&str> = text.lines().collect();
    let col = |line: u32| lines.get(line as usize - 1).map_or(0, |l| l.len() - l.trim_start().len());
    // The class we are in, its column, and the column its methods start at.
    let mut class: Option<(String, usize, Option<usize>)> = None;
    let mut keep = vec![];
    for mut s in std::mem::take(&mut out.symbols) {
        let c = col(s.line);
        if class.as_ref().is_some_and(|k| c <= k.1) {
            class = None;
        }
        if s.kind == "class" {
            class = Some((s.name.clone(), c, None));
        } else if let Some((name, _, first)) = &mut class {
            if c > *first.get_or_insert(c) {
                continue; // A function inside a method.
            }
            s.kind = "method".into();
            s.owner = Some(name.clone());
        } else if c > 0 {
            continue; // A function inside a function.
        }
        keep.push(s);
    }
    out.symbols = keep;
}

fn push(out: &mut Parsed, name: &str, kind: &str, line: u32, raw: &str, public: bool, owner: Option<&str>) {
    let sig = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let sig = sig.trim_end_matches(['{', '=', ' ', ':', '(']);
    out.symbols.push(Symbol {
        name: name.to_string(),
        kind: kind.to_string(),
        line,
        signature: crate::clip(sig, 140).to_string(),
        public,
        owner: owner.map(Into::into),
    });
}
