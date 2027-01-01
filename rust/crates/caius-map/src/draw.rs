//! Places the parts on layers, users above what they use, and writes Mermaid and SVG.

use crate::{ProjectMap, Proof};
use serde::Serialize;
use std::collections::HashSet;

pub const BOX_W: f32 = 164.0;
pub const BOX_H: f32 = 58.0;
const GAP_X: f32 = 20.0;
const GAP_Y: f32 = 62.0;
const PER_ROW: usize = 5;

#[derive(Debug, Clone, Serialize)]
pub struct Placed {
    pub part: usize,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Line {
    pub from: usize,
    pub to: usize,
    pub d: String,
    pub weight: u32,
    pub guessed: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Drawing {
    pub w: f32,
    pub h: f32,
    pub boxes: Vec<Placed>,
    pub lines: Vec<Line>,
}

/// Links worth drawing: no detours. If a uses b and b uses c, the line a to c adds clutter, not knowledge.
fn direct(map: &ProjectMap) -> Vec<(usize, usize, u32, bool)> {
    let n = map.parts.len();
    let mut uses: Vec<HashSet<usize>> = vec![HashSet::new(); n];
    // Break circles: of two parts that use each other, the stronger direction decides who is above.
    for l in &map.part_links {
        let back = map.part_links.iter().find(|o| o.from == l.to && o.to == l.from);
        if back.is_none_or(|b| (l.weight, l.from) > (b.weight, b.from)) {
            uses[l.from].insert(l.to);
        }
    }
    let mut state = vec![0u8; n];
    fn walk(i: usize, uses: &mut Vec<HashSet<usize>>, state: &mut Vec<u8>) {
        state[i] = 1;
        let mut next: Vec<usize> = uses[i].iter().copied().collect();
        next.sort_unstable();
        for j in next {
            match state[j] {
                0 => walk(j, uses, state),
                1 => {
                    uses[i].remove(&j);
                }
                _ => {}
            }
        }
        state[i] = 2;
    }
    let mut order: Vec<usize> = (0..n).collect();
    let used: HashSet<usize> = uses.iter().flatten().copied().collect();
    order.sort_by_key(|i| (used.contains(i), *i));
    for i in order {
        if state[i] == 0 {
            walk(i, &mut uses, &mut state);
        }
    }
    let reach = |from: usize, to: usize| {
        let mut seen = HashSet::new();
        let mut todo: Vec<usize> = uses[from].iter().copied().filter(|x| *x != to).collect();
        while let Some(x) = todo.pop() {
            if x == to {
                return true;
            }
            if seen.insert(x) {
                todo.extend(uses[x].iter().copied());
            }
        }
        false
    };
    let mut out: Vec<(usize, usize, u32, bool)> = map
        .part_links
        .iter()
        .filter(|l| uses[l.from].contains(&l.to) && !reach(l.from, l.to))
        .map(|l| (l.from, l.to, l.weight, l.proof == Proof::Inferred))
        .collect();
    out.sort_unstable();
    out
}

pub fn place(map: &ProjectMap) -> Drawing {
    let n = map.parts.len();
    let lines = direct(map);
    let touched: HashSet<usize> = lines.iter().flat_map(|l| [l.0, l.1]).collect();
    // Longest way from the top decides the layer.
    let mut layer = vec![0usize; n];
    for _ in 0..n {
        let mut moved = false;
        for (a, b, ..) in &lines {
            if layer[*b] < layer[*a] + 1 {
                layer[*b] = layer[*a] + 1;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    // Pull parts that start too high down to just above what they use.
    for i in 0..n {
        if !lines.iter().any(|l| l.1 == i)
            && let Some(m) = lines.iter().filter(|l| l.0 == i).map(|l| layer[l.1]).min()
        {
            layer[i] = m.saturating_sub(1);
        }
    }
    let depth = layer.iter().copied().max().unwrap_or(0) + 1;
    let mut rows: Vec<Vec<usize>> = vec![vec![]; depth];
    for i in (0..n).filter(|i| touched.contains(i)) {
        rows[layer[i]].push(i);
    }
    let mut pos = vec![0f32; n];
    let spread = |row: &[usize], pos: &mut Vec<f32>| {
        let mid = (row.len() as f32 - 1.0) / 2.0;
        row.iter().enumerate().for_each(|(k, i)| pos[*i] = k as f32 - mid);
    };
    rows.iter().for_each(|r| spread(r, &mut pos));
    for turn in 0..12 {
        let down = turn % 2 == 0;
        let ids: Vec<usize> = if down { (0..depth).collect() } else { (0..depth).rev().collect() };
        for l in ids {
            let mut row = std::mem::take(&mut rows[l]);
            let pull = |i: usize| {
                let near: Vec<f32> = lines
                    .iter()
                    .filter_map(|(a, b, ..)| if down { (*b == i).then(|| pos[*a]) } else { (*a == i).then(|| pos[*b]) })
                    .collect();
                if near.is_empty() { pos[i] } else { near.iter().sum::<f32>() / near.len() as f32 }
            };
            let mut keyed: Vec<(f32, usize)> = row.iter().map(|i| (pull(*i), *i)).collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            row = keyed.into_iter().map(|k| k.1).collect();
            spread(&row, &mut pos);
            rows[l] = row;
        }
    }
    // Wide layers wrap, and parts without links stand at the end.
    let mut shelves: Vec<Vec<usize>> = vec![];
    for r in rows.into_iter().filter(|r| !r.is_empty()) {
        let k = r.len().div_ceil(PER_ROW);
        r.chunks(r.len().div_ceil(k)).for_each(|c| shelves.push(c.to_vec()));
    }
    let mut lone: Vec<usize> = (0..n).filter(|i| !touched.contains(i)).collect();
    lone.sort_by_key(|i| std::cmp::Reverse(map.parts[*i].lines));
    lone.chunks(PER_ROW).for_each(|c| shelves.push(c.to_vec()));
    let widest = shelves.iter().map(Vec::len).max().unwrap_or(1) as f32;
    let w = widest * (BOX_W + GAP_X) - GAP_X + 48.0;
    let mut out = Drawing { w, ..Default::default() };
    let mut spot = vec![(0f32, 0f32); n];
    let mut y = 24.0;
    for s in &shelves {
        let row_w = s.len() as f32 * (BOX_W + GAP_X) - GAP_X;
        for (k, i) in s.iter().enumerate() {
            let x = (w - row_w) / 2.0 + k as f32 * (BOX_W + GAP_X);
            spot[*i] = (x, y);
            out.boxes.push(Placed { part: *i, x, y });
        }
        y += BOX_H + GAP_Y;
    }
    out.h = y - GAP_Y + 24.0;
    for (a, b, weight, guessed) in &lines {
        // Ports are spread over the edge of the box so that lines do not start from one point.
        let port = |me: usize, other: usize, from: bool| {
            let mut near: Vec<usize> = lines
                .iter()
                .filter_map(|l| if from { (l.0 == me).then_some(l.1) } else { (l.1 == me).then_some(l.0) })
                .collect();
            near.sort_by(|p, q| spot[*p].0.total_cmp(&spot[*q].0).then(p.cmp(q)));
            let k = near.iter().position(|x| *x == other).unwrap_or(0) as f32;
            spot[me].0 + BOX_W * (k + 1.0) / (near.len() as f32 + 1.0)
        };
        let (x1, y1) = (port(*a, *b, true), spot[*a].1 + BOX_H);
        let (x2, y2) = (port(*b, *a, false), spot[*b].1);
        let bend = ((y2 - y1).abs() * 0.5).clamp(24.0, 120.0);
        let d = format!("M{x1:.1} {y1:.1} C{x1:.1} {:.1} {x2:.1} {:.1} {x2:.1} {y2:.1}", y1 + bend, y2 - bend);
        out.lines.push(Line { from: *a, to: *b, d, weight: *weight, guessed: *guessed });
    }
    out
}

fn label(s: &str) -> String {
    s.replace('"', "'").replace(['[', ']', '{', '}', '<', '>', '|'], " ")
}

/// A flowchart that GitHub, editors and models all understand.
pub fn mermaid(map: &ProjectMap) -> String {
    let mut out = String::from("flowchart TD\n");
    let lines = direct(map);
    for p in map.parts.iter().filter(|p| p.kind != "files" || lines.iter().any(|l| l.0 == p.id || l.1 == p.id)) {
        let (a, b) = if p.kind == "program" { ("([", "])") } else { ("[", "]") };
        out.push_str(&format!("  P{}{a}\"{}\"{b}\n", p.id, label(&p.name)));
    }
    for (a, b, _, guessed) in lines {
        out.push_str(&format!("  P{a} {} P{b}\n", if guessed { "-.->" } else { "-->" }));
    }
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A picture that needs no program to open it. It follows the light or dark setting of the viewer.
pub fn svg(map: &ProjectMap) -> String {
    let d = place(map);
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {:.0} {:.0}\" font-family=\"system-ui, sans-serif\">\n<title>Map of {}</title>\n<style>.b{{fill:#fff;stroke:#c9cad3}}.p{{stroke:#4d67fb;stroke-width:1.6}}.t{{fill:#15161c;font-size:13px;font-weight:600}}.s{{fill:#63646f;font-size:11px}}.l{{fill:none;stroke:#a9abb8}}.g{{stroke-dasharray:4 4}}@media(prefers-color-scheme:dark){{.b{{fill:#232324;stroke:#4a4a4e}}.p{{stroke:#7b8fff}}.t{{fill:#ececee}}.s{{fill:#a4a4ab}}.l{{stroke:#5c5c63}}}}</style>\n",
        d.w,
        d.h,
        esc(&map.name)
    );
    for l in &d.lines {
        let w = 1.0 + (l.weight as f32).ln().max(0.0) * 0.25;
        s.push_str(&format!(
            "<path class=\"l{}\" stroke-width=\"{w:.2}\" d=\"{}\"/>\n",
            if l.guessed { " g" } else { "" },
            l.d
        ));
    }
    for b in &d.boxes {
        let p = &map.parts[b.part];
        s.push_str(&format!(
            "<g><title>{}</title><rect class=\"b{}\" x=\"{:.1}\" y=\"{:.1}\" width=\"{BOX_W}\" height=\"{BOX_H}\" rx=\"10\"/><text class=\"t\" x=\"{:.1}\" y=\"{:.1}\">{}</text><text class=\"s\" x=\"{:.1}\" y=\"{:.1}\">{} {}, {} lines</text></g>\n",
            esc(p.about.as_deref().unwrap_or(&p.dir)),
            if p.kind == "program" { " p" } else { "" },
            b.x,
            b.y,
            b.x + 13.0,
            b.y + 25.0,
            esc(crate::clip(&p.name, 21)),
            b.x + 13.0,
            b.y + 43.0,
            p.files.len(),
            if p.files.len() == 1 { "file" } else { "files" },
            p.lines
        ));
    }
    s.push_str("</svg>\n");
    s
}
