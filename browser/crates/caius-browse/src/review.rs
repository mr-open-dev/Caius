//! Checks a page the way a careful colleague would, with measurements from the layout instead of
//! opinions. The agent runs this after it changed an interface.

use crate::mark::{attr, clickable, contrast, is_large, name_of, own_text, selector, tag};
use crate::page::Page;
use crate::{NodeId, clip, quote};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finding {
    /// high, medium or low
    pub level: &'static str,
    pub what: String,
    pub selector: String,
    pub rect: Option<[f32; 4]>,
}

impl Page {
    pub fn review(&self) -> Vec<Finding> {
        let mut out: Vec<Finding> = vec![];
        let width = self.view().width as f32;
        let all: Vec<NodeId> = self.doc().query_selector_all("body, body *").map(|v| v.to_vec()).unwrap_or_default();
        let rects: HashMap<NodeId, [f32; 4]> = all.iter().filter_map(|n| Some((*n, self.rect(*n)?))).collect();
        let d = self.doc();
        let mut add = |level, what: String, n: Option<NodeId>| {
            out.push(Finding {
                level,
                what,
                selector: n.map(|n| selector(&d, n)).unwrap_or_default(),
                rect: n.and_then(|n| rects.get(&n).copied()),
            });
        };
        let seen = |n: NodeId| {
            rects.get(&n).is_some_and(|r| r[2] > 1.0 && r[3] > 1.0)
                && d.resolved_style_value(n, "visibility") != "hidden"
                && d.resolved_style_value(n, "opacity") != "0"
        };
        let mut last = 0u8;
        let mut ids: HashMap<String, u32> = HashMap::new();
        // One finding per kind of element is enough: ten equal links are one problem.
        let mut told: HashMap<String, u32> = HashMap::new();
        let mut first = |key: String| {
            let n = told.entry(key).or_default();
            *n += 1;
            *n == 1
        };
        let mut wide: Option<(NodeId, f32)> = None;
        for n in all.iter().copied() {
            let t = tag(&d, n);
            if let Some(i) = attr(&d, n, "id") {
                *ids.entry(i).or_default() += 1;
            }
            let class = attr(&d, n, "class").unwrap_or_default();
            // A picture that did not load has no size, and needs its text the most.
            if t == "img"
                && attr(&d, n, "alt").is_none()
                && d.resolved_style_value(n, "display") != "none"
                && first(format!("alt {class}"))
            {
                add("medium", "Picture without alternative text".into(), Some(n));
            }
            if !seen(n) {
                continue;
            }
            let r = rects[&n];
            let text = own_text(&d, n);
            if !text.is_empty()
                && attr(&d, n, "disabled").is_none()
                && let Some(c) = contrast(&d, n)
            {
                let need = if is_large(&d, n) { 3.0 } else { 4.5 };
                if c < need && first(format!("contrast {t}.{class}")) {
                    let level = if c < need * 0.6 { "high" } else { "medium" };
                    add(
                        level,
                        format!("Text \"{}\" is hard to read: contrast {c:.1} to 1, needs {need}", quote(&text, 50)),
                        Some(n),
                    );
                }
            }
            if clickable(&d, n) {
                // A link inside a sentence is as high as its line, and that is fine.
                let inline = t == "a" && d.resolved_style_value(n, "display") == "inline";
                // Boxes to tick have the size the system gives them, and their label can be tapped too.
                let tick = matches!(attr(&d, n, "type").as_deref(), Some("checkbox" | "radio"));
                if !inline && !tick && (r[2] < 24.0 || r[3] < 24.0) && first(format!("small {t}.{class}")) {
                    let name = name_of(&d, n);
                    let who = if name.is_empty() {
                        format!("This {}", crate::mark::kind_of(&d, n))
                    } else {
                        format!("\"{}\"", quote(&name, 40))
                    };
                    add(
                        "medium",
                        format!("{who} is only {:.0} by {:.0} pixels. 24 by 24 is the least for a finger", r[2], r[3]),
                        Some(n),
                    );
                }
                if name_of(&d, n).trim().is_empty() && first(format!("name {t}.{class}")) {
                    let what = if matches!(t.as_str(), "input" | "select" | "textarea") {
                        "This field has no label"
                    } else {
                        "This has no name, so a screen reader cannot say what it does"
                    };
                    add("high", what.into(), Some(n));
                }
            }
            if let [b'h', l @ b'1'..=b'6'] = t.as_bytes() {
                let l = l - b'0';
                if last > 0 && l > last + 1 {
                    add("low", format!("Heading jumps from level {last} to {l}: \"{}\"", quote(&text, 50)), Some(n));
                }
                last = l;
            }
            let right = r[0] + r[2];
            // The innermost element that sticks out is the cause; its parents only follow.
            if right > width + 1.0
                && r[0] < width
                && !matches!(d.resolved_style_value(n, "position").as_str(), "fixed" | "absolute")
                && wide.is_none_or(|(_, w)| right >= w)
            {
                wide = Some((n, right));
            }
        }
        if let Some((n, right)) = wide
            && d.try_root_element().is_some_and(|r| r.scrollable_overflow().width() > f64::from(width) + 1.0)
        {
            add(
                "high",
                format!("The page is wider than the window by {:.0} pixels, so it scrolls sideways", right - width),
                Some(n),
            );
        }
        for (i, n) in ids.into_iter().filter(|x| x.1 > 1 && !x.0.is_empty()) {
            add("low", format!("The id \"{i}\" is used {n} times"), None);
        }
        let root = d.try_root_element().map(|r| r.id);
        if root.is_some_and(|r| attr(&d, r, "lang").is_none()) {
            add("low", "The page does not say which language it is in (lang on <html>)".into(), None);
        }
        if d.find_title_node().is_none() {
            add("medium", "The page has no title".into(), None);
        }
        if d.query_selector("meta[name=viewport]").is_ok_and(|v| v.is_none()) {
            add("medium", "No viewport setting: phones will show the page tiny".into(), None);
        }
        for n in self.notes.iter().filter(|n| matches!(n.level.as_str(), "error" | "load")).take(12) {
            add(
                "high",
                format!("{}: {}", if n.level == "error" { "Script error" } else { "Did not load" }, clip(&n.text, 300)),
                None,
            );
        }
        let rank = |l: &str| ["high", "medium", "low"].iter().position(|x| *x == l);
        out.sort_by_key(|f| rank(f.level));
        out
    }

    /// The findings as text for a model.
    pub fn review_text(&self) -> String {
        let f = self.review();
        if f.is_empty() {
            return "No problems found by the automatic checks: contrast, sizes, names, headings, width, errors.\n"
                .into();
        }
        f.iter()
            .map(|f| {
                let place = f
                    .rect
                    .map(|r| format!(" at {:.0},{:.0} size {:.0}x{:.0}", r[0], r[1], r[2], r[3]))
                    .unwrap_or_default();
                let sel = if f.selector.is_empty() { String::new() } else { format!(" [{}]{place}", f.selector) };
                format!("{}: {}{sel}\n", f.level, f.what)
            })
            .collect()
    }
}
