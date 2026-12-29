//! The browser, the project map and the handoff as an MCP server on standard input and output. Caius,
//! Claude Code, Codex and others can use it without a change to their code.

use caius_browse::View;
use caius_browse::policy::Policy;
use caius_browse::tools::{Browser, Reach};
use caius_map::Mapper;
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::PathBuf;

fn map_tools() -> Vec<Value> {
    let s = |d: &str| json!({"type": "string", "description": d});
    let read = json!({"readOnlyHint": true, "openWorldHint": false});
    vec![
        json!({"name": "map_project", "description": "One small map of the whole project: its parts, a diagram of which part uses which, the most important files and what they declare with exact line numbers. Read this first instead of opening files to find your way.", "annotations": read,
            "inputSchema": {"type": "object", "properties": {"task": s("What you are about to do. Files that fit it come first."), "tokens": {"type": "integer", "description": "Size of the answer, 4000 if left out"}}}}),
        json!({"name": "map_look", "description": "Details from the map: a part, a file (what it uses, what uses it, how far a change reaches) or the place where a name is declared.", "annotations": read,
            "inputSchema": {"type": "object", "properties": {"what": s("Name of a part, path of a file, or a name in the code")}, "required": ["what"]}}),
        json!({"name": "handoff_read", "description": "The handoff another AI left in this project, if there is one. Read it before you start.", "annotations": read, "inputSchema": {"type": "object", "properties": {}}}),
    ]
}

pub fn serve(root: PathBuf, policy: Policy, view: View) -> std::io::Result<()> {
    let mut browser: Option<Browser> = None;
    let mut mapper = Mapper::default();
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(m) = serde_json::from_str::<Value>(&line) else {
            writeln!(
                out,
                "{}",
                json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "not JSON"}})
            )?;
            continue;
        };
        // Notifications have no id and get no answer.
        let Some(id) = m.get("id").filter(|i| !i.is_null()).cloned() else { continue };
        let p = &m["params"];
        let result = match m["method"].as_str().unwrap_or("") {
            "initialize" => Ok(json!({
                "protocolVersion": p["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "caius-browser", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Call handoff_read and map_project before you start on a project. After changing an interface, open it with browser_open and run browser_review."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => {
                let mut list = map_tools();
                list.extend(Browser::tools().into_iter().map(|(name, about, schema, reach)| {
                    json!({"name": name, "description": about, "inputSchema": schema, "annotations": {"readOnlyHint": reach == Reach::Read, "destructiveHint": reach == Reach::Act, "openWorldHint": reach != Reach::Read}})
                }));
                Ok(json!({"tools": list}))
            }
            "tools/call" => {
                let (name, a) = (p["name"].as_str().unwrap_or(""), &p["arguments"]);
                let text = |t: String| Ok(json!({"content": [{"type": "text", "text": t}]}));
                match name {
                    "map_project" | "map_look" => {
                        let title = root.file_name().map_or("project".into(), |n| n.to_string_lossy().into_owned());
                        let map = mapper.update(&title, &caius_map::read_folder(&root));
                        text(if name == "map_look" {
                            map.look(a["what"].as_str().unwrap_or(""))
                        } else {
                            map.for_model(
                                a["tokens"].as_u64().unwrap_or(4000).clamp(500, 40_000) as usize,
                                a["task"].as_str().unwrap_or(""),
                            )
                        })
                    }
                    "handoff_read" => text(
                        caius_handoff::resume(&root)
                            .unwrap_or_else(|| "There is no HANDOFF.md. Nobody was interrupted here.".into()),
                    ),
                    _ => {
                        let b = browser.get_or_insert_with(|| Browser::new(policy.clone(), view.clone()));
                        let r = b.call(name, a);
                        let mut content = vec![
                            json!({"type": "text", "text": r.ask.map_or(r.text, |s| format!("Not opened. The person has to allow this: {s}. They can add it with --allow HOST:PORT when they start caius-browser."))}),
                        ];
                        if let Some(png) = r.png {
                            use base64::Engine;
                            content.push(json!({"type": "image", "mimeType": "image/png", "data": base64::engine::general_purpose::STANDARD.encode(png)}));
                        }
                        Ok(json!({"content": content, "isError": r.failed}))
                    }
                }
            }
            other => Err(json!({"code": -32601, "message": format!("unknown method {other}")})),
        };
        let answer = match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": e}),
        };
        writeln!(out, "{answer}")?;
        out.flush()?;
    }
    Ok(())
}
