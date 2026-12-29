//! A page as text for a model: headings, paragraphs, and a number for everything it can use.
//! This costs a small part of the tokens of the HTML, and `click 7` cannot miss.

use crate::mark::{attr, kind_of, name_of, tag};
use crate::page::Page;
use crate::{NodeId, clip, squeeze};
use blitz_dom::{BaseDocument, NodeData};

fn hidden(d: &BaseDocument, n: NodeId) -> bool {
    matches!(tag(d, n).as_str(), "script" | "style" | "noscript" | "template" | "head" | "link" | "meta")
        || attr(d, n, "aria-hidden").as_deref() == Some("true")
        || d.resolved_style_value(n, "display") == "none"
        || d.resolved_style_value(n, "visibility") == "hidden"
}

fn block(tag: &str) -> bool {
    !matches!(
        tag,
        "a" | "span"
            | "b"
            | "i"
            | "em"
            | "strong"
            | "code"
            | "small"
            | "sub"
            | "sup"
            | "abbr"
            | "mark"
            | "time"
            | "u"
            | "s"
            | "q"
            | "cite"
            | "kbd"
            | "label"
            | "font"
            | "tt"
    )
}

const VOID: &[&str] =
    &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"];

/// The HTML of a node, written so that a parser reads the same tree back.
pub(crate) fn html(d: &BaseDocument, n: NodeId, out: &mut String) {
    let Some(x) = d.get_node(n) else { return };
    match &x.data {
        NodeData::Text(t) => {
            let raw = x.parent.is_some_and(|p| {
                matches!(
                    tag(d, p).as_str(),
                    "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext"
                )
            });
            if raw {
                out.push_str(&t.content);
            } else {
                out.push_str(
                    &t.content
                        .replace('&', "&amp;")
                        .replace('\u{a0}', "&nbsp;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;"),
                );
            }
        }
        NodeData::Comment { contents } => out.push_str(&format!("<!--{contents}-->")),
        NodeData::Element(e) => {
            let t = &*e.name.local;
            out.push_str(&format!("<{t}"));
            for a in x.attrs().unwrap_or(&[]) {
                out.push_str(&format!(
                    " {}=\"{}\"",
                    a.name.local,
                    a.value.replace('&', "&amp;").replace('\u{a0}', "&nbsp;").replace('"', "&quot;")
                ));
            }
            out.push('>');
            if !VOID.contains(&t) {
                x.children.iter().for_each(|k| html(d, *k, out));
                out.push_str(&format!("</{t}>"));
            }
        }
        _ => x.children.iter().for_each(|k| html(d, *k, out)),
    }
}

struct Writer<'a> {
    d: &'a BaseDocument,
    out: String,
    line: String,
    refs: Vec<NodeId>,
    most: usize,
}

impl Writer<'_> {
    fn end(&mut self) {
        let l = squeeze(&self.line);
        self.line.clear();
        if !l.is_empty() && self.out.len() < self.most {
            self.out.push_str(&l);
            self.out.push('\n');
        }
    }

    fn walk(&mut self, n: NodeId, depth: usize) {
        if self.out.len() >= self.most || depth > 200 {
            return;
        }
        let Some(x) = self.d.get_node(n) else { return };
        match &x.data {
            NodeData::Text(t) => {
                self.line.push_str(&t.content);
                return;
            }
            NodeData::Element(_) | NodeData::Document(_) => {}
            _ => return,
        }
        let t = tag(self.d, n);
        if !t.is_empty() && hidden(self.d, n) {
            return;
        }
        let d = self.d;
        let number = |w: &mut Self| {
            w.refs.push(n);
            w.refs.len()
        };
        match t.as_str() {
            "a" if attr(d, n, "href").is_some() => {
                let name = name_of(d, n);
                if !name.is_empty() {
                    let i = number(self);
                    self.line.push_str(&format!(" [{i}] {} ", clip(&name, 120)));
                }
                return;
            }
            "button" | "summary" => {
                let i = number(self);
                self.line.push_str(&format!(
                    " [{i}] button \"{}\"{} ",
                    clip(&name_of(d, n), 80),
                    if attr(d, n, "disabled").is_some() { " (disabled)" } else { "" }
                ));
                return;
            }
            "input" | "textarea" | "select" => {
                if attr(d, n, "type").as_deref() == Some("hidden") {
                    return;
                }
                let i = number(self);
                let e = d.get_node(n).and_then(|n| n.element_data());
                let value = match (e.and_then(|e| e.checkbox_input_checked()), e.and_then(|e| e.text_input_data())) {
                    (Some(on), _) => {
                        if on {
                            "on".into()
                        } else {
                            "off".into()
                        }
                    }
                    (_, Some(_)) if attr(d, n, "type").as_deref() == Some("password") => "(hidden)".into(),
                    (_, Some(t)) => format!("\"{}\"", clip(&t.editor.text().to_string(), 200)),
                    _ => format!("\"{}\"", attr(d, n, "value").unwrap_or_default()),
                };
                self.line.push_str(&format!(" [{i}] {} \"{}\" = {value} ", kind_of(d, n), clip(&name_of(d, n), 80)));
                return;
            }
            "img" => {
                if let Some(a) = attr(d, n, "alt").filter(|a| !a.trim().is_empty()) {
                    self.line.push_str(&format!(" (picture: {}) ", clip(&a, 120)));
                }
                return;
            }
            "br" => return self.end(),
            "hr" => {
                self.end();
                self.line.push_str("---");
                return self.end();
            }
            "pre" => {
                self.end();
                let c = d.get_node(n).map(|n| n.text_content()).unwrap_or_default();
                self.out.push_str(&format!("```\n{}\n```\n", clip(c.trim_end(), 3000)));
                return;
            }
            "svg" | "canvas" | "video" | "audio" | "iframe" => return,
            _ => {}
        }
        // Buttons that are made of other elements.
        if attr(d, n, "role").is_some_and(|r| matches!(r.as_str(), "button" | "tab" | "menuitem" | "switch"))
            || attr(d, n, "onclick").is_some()
        {
            let i = number(self);
            self.line.push_str(&format!(" [{i}] {} \"{}\" ", kind_of(d, n), clip(&name_of(d, n), 80)));
            return;
        }
        let is_block = block(&t);
        if is_block {
            self.end();
        }
        match t.as_str() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.line.push_str(&"#".repeat(usize::from(t.as_bytes()[1] - b'0')));
                self.line.push(' ');
            }
            "li" => self.line.push_str("- "),
            _ => {}
        }
        let cells = t == "tr";
        for k in x.children.iter() {
            if cells && !self.line.is_empty() {
                self.line.push_str(" | ");
            }
            if cells && let Some(c) = d.get_node(*k).filter(|c| matches!(c.data, NodeData::Element(_))) {
                // A row of a table stays one line.
                c.children.iter().for_each(|k| self.walk(*k, depth + 2));
                continue;
            }
            self.walk(*k, depth + 1);
        }
        if is_block {
            self.end();
        }
    }
}

impl Page {
    /// The page for a model. The numbers in brackets stay valid until the next call.
    pub fn read(&mut self, most: usize) -> String {
        let (out, refs) = {
            let d = self.doc();
            let mut w = Writer { d: &d, out: String::new(), line: String::new(), refs: vec![], most };
            let start = d.find_body_node().map_or(d.root_node().id, |b| b.id);
            w.walk(start, 0);
            w.end();
            if w.out.len() >= most {
                w.out.push_str("(shortened)\n");
            }
            (w.out, w.refs)
        };
        self.refs = refs;
        out
    }

    /// What a number, a selector or the visible words of a button or link stand for.
    pub fn target(&self, what: &str) -> Option<NodeId> {
        let w = what.trim();
        if let Ok(i) = w.trim_matches(['[', ']', '#']).parse::<usize>()
            && !w.starts_with('#')
        {
            return self.refs.get(i.checked_sub(1)?).copied().filter(|n| self.doc().get_node(*n).is_some());
        }
        if let Some(n) = self.find(w) {
            return Some(n);
        }
        let d = self.doc();
        let all = d.query_selector_all("a[href],button,input,textarea,select,summary,[role=button],[role=tab]").ok()?;
        let low = w.to_lowercase();
        let near = |exact: bool| {
            all.iter().copied().find(|n| {
                let name = name_of(&d, *n).to_lowercase();
                if exact { name == low } else { name.contains(&low) }
            })
        };
        // "text field" or "checkbox" finds the first one of its kind.
        near(true).or_else(|| near(false)).or_else(|| all.iter().copied().find(|n| kind_of(&d, *n) == low))
    }
}
