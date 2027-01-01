//! Request bodies for each API. Output is deterministic so prompt caches stay warm (AG-12).
use crate::{ModelRequest, Turn, call_names};
use caius_types::{Block, Role};
use serde_json::{Value, json};

/// Gemini's OpenAI-compatible API sends a `thought_signature` with each tool call and rejects the
/// next request when it is not sent back. The stream keeps it after this marker in the tool-call id.
pub(crate) const SIG: &str = "#ts=";

/// The id without the signature, and the signature if there is one.
pub(crate) fn split_sig(id: &str) -> (&str, Option<&str>) {
    match id.split_once(SIG) {
        Some((base, sig)) => (base, Some(sig)),
        None => (id, None),
    }
}

fn text_of(b: &Block) -> Option<&str> {
    match b {
        Block::Text { text } | Block::Context { text } | Block::Summary { text, .. } => Some(text),
        _ => None,
    }
}

fn joined(t: &Turn) -> String {
    t.blocks.iter().filter_map(text_of).collect::<Vec<_>>().join("\n\n")
}

pub fn anthropic(r: &ModelRequest) -> Value {
    let mut msgs: Vec<(&str, Vec<Value>)> = vec![];
    for t in &r.turns {
        let role = if t.role == Role::Assistant { "assistant" } else { "user" };
        let content: Vec<Value> = t
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Image { media_type, data } => {
                    Some(json!({"type":"image","source":{"type":"base64","media_type":media_type,"data":data}}))
                }
                Block::ToolUse { id, name, input } => {
                    Some(json!({"type":"tool_use","id":id,"name":name,"input":input}))
                }
                Block::ToolResult { id, content, is_error } => {
                    Some(json!({"type":"tool_result","tool_use_id":id,"content":content,"is_error":is_error}))
                }
                // The API refuses empty text blocks.
                b => text_of(b).filter(|t| !t.trim().is_empty()).map(|t| json!({"type":"text","text":t})),
            })
            .collect();
        if content.is_empty() {
            continue;
        }
        match msgs.last_mut() {
            Some((r, c)) if *r == role => c.extend(content),
            _ => msgs.push((role, content)),
        }
    }
    let cache = json!({"type":"ephemeral"});
    if r.prompt_caching
        && let Some(b) = msgs.last_mut().and_then(|m| m.1.last_mut())
    {
        b["cache_control"] = cache.clone();
    }
    let mut sys = json!({"type":"text","text":r.system});
    if r.prompt_caching {
        sys["cache_control"] = cache;
    }
    let mut body = json!({
        "model": r.model,
        "max_tokens": r.max_tokens,
        "stream": true,
        "system": [sys],
        "messages": msgs.into_iter().map(|(role, content)| json!({"role":role,"content":content})).collect::<Vec<_>>(),
    });
    if !r.tools.is_empty() {
        body["tools"] = r
            .tools
            .iter()
            .map(|t| json!({"name":t.name,"description":t.description,"input_schema":t.schema}))
            .collect();
    }
    body
}

fn functions(r: &ModelRequest) -> Value {
    r.tools
        .iter()
        .map(
            |t| json!({"type":"function","function":{"name":t.name,"description":t.description,"parameters":t.schema}}),
        )
        .collect()
}

pub fn openai(r: &ModelRequest) -> Value {
    let mut msgs = vec![json!({"role":"system","content":r.system})];
    for t in &r.turns {
        for b in &t.blocks {
            if let Block::ToolResult { id, content, .. } = b {
                msgs.push(json!({"role":"tool","tool_call_id":split_sig(id).0,"content":content}));
            }
        }
        let text = joined(t);
        if t.role == Role::Assistant {
            let calls: Vec<Value> = t
                .blocks
                .iter()
                .filter_map(|b| {
                    if let Block::ToolUse { id, name, input } = b {
                        let (base, sig) = split_sig(id);
                        let f = json!({"name":name,"arguments":input.to_string()});
                        let mut call = json!({"id":base,"type":"function","function":f});
                        if let Some(sig) = sig {
                            call["extra_content"] = json!({"google":{"thought_signature":sig}});
                        }
                        Some(call)
                    } else {
                        None
                    }
                })
                .collect();
            let mut m = json!({"role":"assistant","content":text});
            if !calls.is_empty() {
                m["tool_calls"] = calls.into();
            } else if text.is_empty() {
                continue;
            }
            msgs.push(m);
            continue;
        }
        let images: Vec<Value> = t
            .blocks
            .iter()
            .filter_map(|b| {
                if let Block::Image { media_type, data } = b {
                    Some(json!({"type":"image_url","image_url":{"url":format!("data:{media_type};base64,{data}")}}))
                } else {
                    None
                }
            })
            .collect();
        if images.is_empty() {
            if !text.is_empty() {
                msgs.push(json!({"role":"user","content":text}));
            }
        } else {
            let mut c = vec![json!({"type":"text","text":text})];
            c.extend(images);
            msgs.push(json!({"role":"user","content":c}));
        }
    }
    let mut body = json!({"model":r.model,"messages":msgs,"stream":true,"stream_options":{"include_usage":true},"max_tokens":r.max_tokens});
    if !r.tools.is_empty() {
        body["tools"] = functions(r);
    }
    body
}

pub fn ollama(r: &ModelRequest, num_ctx: Option<u32>) -> Value {
    let names = call_names(&r.turns);
    let mut msgs = vec![json!({"role":"system","content":r.system})];
    for t in &r.turns {
        for b in &t.blocks {
            if let Block::ToolResult { id, content, .. } = b {
                msgs.push(json!({"role":"tool","content":content,"tool_name":names.get(id.as_str()).unwrap_or(&"")}));
            }
        }
        let text = joined(t);
        let calls: Vec<Value> = t
            .blocks
            .iter()
            .filter_map(|b| {
                if let Block::ToolUse { name, input, .. } = b {
                    Some(json!({"function":{"name":name,"arguments":input}}))
                } else {
                    None
                }
            })
            .collect();
        let images: Vec<&str> = t
            .blocks
            .iter()
            .filter_map(|b| if let Block::Image { data, .. } = b { Some(data.as_str()) } else { None })
            .collect();
        if text.is_empty() && calls.is_empty() && images.is_empty() {
            continue;
        }
        let mut m = json!({"role": if t.role == Role::Assistant { "assistant" } else { "user" }, "content": text});
        if !calls.is_empty() {
            m["tool_calls"] = calls.into();
        }
        if !images.is_empty() {
            m["images"] = json!(images);
        }
        msgs.push(m);
    }
    let mut body = json!({"model":r.model,"messages":msgs,"stream":true,"options":{"num_predict":r.max_tokens}});
    if let Some(n) = num_ctx {
        body["options"]["num_ctx"] = n.into();
    }
    if !r.tools.is_empty() {
        body["tools"] = functions(r);
    }
    body
}

#[cfg(test)]
mod sig_tests {
    use super::split_sig;

    #[test]
    fn the_signature_is_split_from_the_id() {
        assert_eq!(split_sig("call_1#ts=ab/c+d="), ("call_1", Some("ab/c+d=")));
        assert_eq!(split_sig("call_1"), ("call_1", None));
    }
}
