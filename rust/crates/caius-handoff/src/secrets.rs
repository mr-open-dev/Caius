//! A handoff is a file in the project and may end up in Git, so keys must not get into it.

const STARTS: &[&str] = &[
    "sk-",
    "sk_live_",
    "sk_test_",
    "rk_live_",
    "ghp_",
    "gho_",
    "ghs_",
    "ghu_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "xapp-",
    "AKIA",
    "ASIA",
    "AIza",
    "ya29.",
    "npm_",
    "pypi-",
    "hf_",
    "dop_v1_",
    "SG.",
    "shpat_",
    "eyJhbGci",
    "whsec_",
    "gsk_",
    "xai-",
];
const NAMES: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "api-key",
    "authorization",
    "private_key",
    "access_key",
];

const GONE: &str = "[hidden secret]";

fn edge(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ',' | ';' | '(' | ')' | '<' | '>' | '[' | ']' | '{' | '}')
}

fn looks_random(w: &str) -> bool {
    w.len() >= 8
        && w.chars().any(|c| c.is_ascii_digit())
        && w.chars().any(|c| c.is_alphabetic())
        && !w.contains("://")
        && !w.contains('/')
}

/// The text with keys, tokens and passwords replaced.
pub fn hide(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_key = false;
    for line in text.split_inclusive('\n') {
        if line.contains("-----BEGIN") && line.contains("PRIVATE KEY") {
            in_key = true;
            out.push_str(GONE);
            out.push('\n');
        }
        if in_key {
            in_key = !(line.contains("-----END") && line.contains("KEY"));
            continue;
        }
        let low = line.to_lowercase();
        let named = NAMES.iter().filter_map(|n| low.find(n).map(|i| i + n.len())).min();
        let mut start = 0;
        let flush = |from: usize, to: usize, out: &mut String| {
            let w = &line[from..to];
            // `KEY=value` is one word: judge the value alone.
            let (head, v) = w.rfind(['=', ':']).filter(|i| *i + 1 < w.len()).map_or(("", w), |i| w.split_at(i + 1));
            let known = STARTS.iter().any(|s| v.starts_with(s) && v.len() >= s.len() + 12);
            let after_name =
                named.is_some_and(|n| from + head.len() >= n && line.is_char_boundary(n)) && looks_random(v);
            let in_url = w
                .find("://")
                .and_then(|i| w[i + 3..].find('@').map(|j| (i + 3, i + 3 + j)))
                .filter(|(a, b)| w[*a..*b].contains(':') && !w[*a..*b].contains('/'));
            if let Some((a, b)) = in_url {
                out.push_str(&format!("{}{GONE}{}", &w[..a], &w[b..]));
            } else if known || after_name {
                out.push_str(head);
                out.push_str(GONE);
            } else {
                out.push_str(w);
            }
        };
        for (i, c) in line.char_indices() {
            if edge(c) {
                flush(start, i, &mut out);
                out.push(c);
                start = i + c.len_utf8();
            }
        }
        flush(start, line.len(), &mut out);
    }
    out
}
