//! Runs the scripts of a page with Boa, a JavaScript engine written in Rust. It interprets and never
//! writes machine code, so the whole class of attacks on just-in-time compilers does not apply.
//! It is also much slower than V8, which is why there is a time budget per page.

use crate::clock;
use blitz_dom::{
    BaseDocument, LocalName, Namespace, NodeData, NodeId, QualName, ScrollBehavior, ScrollLogicalPosition,
};
use boa_engine::context::ContextBuilder;
use boa_engine::module::{Module, ModuleLoader, ModuleRequest, Referrer};
use boa_engine::object::builtins::JsArray;
use boa_engine::object::{FunctionObjectBuilder, JsObject};
use boa_engine::{Context, JsNativeError, JsResult, JsString, JsValue, NativeFunction, Source, js_string};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasher, Hasher};
use std::path::Path;
use std::rc::Rc;
use url::Url;

pub struct Request {
    pub method: String,
    pub url: Url,
    pub body: String,
    pub headers: Vec<(String, String)>,
}

pub struct Answer {
    pub status: u16,
    pub mime: String,
    pub url: String,
    pub text: String,
}

/// What a script can reach outside the page. Everything still goes through the policy.
pub trait Outside {
    fn load(&self, r: Request) -> Result<Answer, String>;
    fn cookies(&self) -> String {
        String::new()
    }
    fn set_cookie(&self, _text: &str) {}
}

/// Nothing. Used in WebAssembly, where a script cannot wait for the network.
pub struct NoOutside;
impl Outside for NoOutside {
    fn load(&self, _: Request) -> Result<Answer, String> {
        Err("scripts have no network in the preview".into())
    }
}

type Doc = Rc<RefCell<BaseDocument>>;

struct Host {
    doc: Doc,
    here: Url,
    view: (f64, f64, f64, bool),
    outside: Rc<dyn Outside>,
    log: Vec<(String, String)>,
    /// The tree changed since the last layout.
    stale: bool,
    go: Option<String>,
    submit: Option<NodeId>,
    stores: [BTreeMap<String, String>; 2],
}

thread_local! {
    /// The page whose script is running. Set for the time of a call, so no native needs a pointer.
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

fn host<R>(f: impl FnOnce(&mut Host) -> R) -> JsResult<R> {
    HOST.with(|h| h.borrow_mut().as_mut().map(f))
        .ok_or_else(|| JsNativeError::error().with_message("the page is gone").into())
}

fn doc<R>(f: impl FnOnce(&mut BaseDocument) -> R) -> JsResult<R> {
    host(|h| {
        let d = h.doc.clone();
        let mut d = d.borrow_mut();
        f(&mut d)
    })
}

/// Changes the tree and remembers that sizes have to be computed again.
fn edit<R>(f: impl FnOnce(&mut BaseDocument) -> R) -> JsResult<R> {
    host(|h| h.stale = true)?;
    doc(f)
}

fn laid_out<R>(f: impl FnOnce(&mut BaseDocument) -> R) -> JsResult<R> {
    let stale = host(|h| std::mem::take(&mut h.stale))?;
    doc(|d| {
        if stale {
            d.resolve(clock::now() / 1000.0);
        }
        f(d)
    })
}

type Args<'a> = &'a [JsValue];
type Out = JsResult<JsValue>;
/// A function that `dom.js` can call.
type Native = fn(&JsValue, Args, &mut Context) -> Out;

fn num(a: Args, i: usize) -> f64 {
    a.get(i).and_then(JsValue::as_number).unwrap_or(-1.0)
}

fn node(a: Args, i: usize) -> Option<NodeId> {
    let n = num(a, i);
    (n >= 1.0).then(|| NodeId::from_u64(n as u64))
}

/// A node that still exists. Every native checks this, because a script can hold on to old ones.
fn live(d: &BaseDocument, a: Args, i: usize) -> Option<NodeId> {
    node(a, i).filter(|n| d.get_node(*n).is_some())
}

fn text(a: Args, i: usize, c: &mut Context) -> JsResult<String> {
    a.get(i).map_or(Ok(String::new()), |v| Ok(v.to_string(c)?.to_std_string_lossy()))
}

fn id(n: Option<NodeId>) -> JsValue {
    JsValue::from(n.map_or(-1.0, |n| n.as_u64() as f64))
}

fn string(s: &str) -> JsValue {
    JsValue::from(JsString::from(s))
}

fn maybe(s: Option<String>) -> JsValue {
    s.map_or(JsValue::null(), |s| string(&s))
}

fn ids(v: impl IntoIterator<Item = NodeId>, c: &mut Context) -> Out {
    let v: Vec<JsValue> = v.into_iter().map(|n| id(Some(n))).collect();
    Ok(JsArray::from_iter(v, c).into())
}

fn strings(v: impl IntoIterator<Item = String>, c: &mut Context) -> Out {
    let v: Vec<JsValue> = v.into_iter().map(|s| string(&s)).collect();
    Ok(JsArray::from_iter(v, c).into())
}

fn numbers(v: &[f64], c: &mut Context) -> Out {
    Ok(JsArray::from_iter(v.iter().map(|n| JsValue::from(*n)).collect::<Vec<_>>(), c).into())
}

pub const HTML: &str = "http://www.w3.org/1999/xhtml";

fn tag_name(tag: &str, ns: &str) -> QualName {
    let ns = match ns {
        "" => HTML,
        n => n,
    };
    QualName::new(None, Namespace::from(ns), LocalName::from(tag))
}

fn attr_name(d: &BaseDocument, n: NodeId, name: &str) -> QualName {
    let html = d.get_node(n).and_then(|n| n.element_data()).is_none_or(|e| &*e.name.ns == HTML);
    let name = if html { name.to_ascii_lowercase() } else { name.to_string() };
    QualName::new(None, Namespace::from(""), LocalName::from(name.as_str()))
}

fn attr(d: &BaseDocument, n: NodeId, name: &str) -> Option<String> {
    let q = attr_name(d, n, name);
    d.get_node(n)?.attr(q.local).map(Into::into)
}

/// Takes the children out without destroying them: scripts often put them back later.
fn empty(d: &mut BaseDocument, n: NodeId) {
    let kids: Vec<NodeId> = d.get_node(n).map(|n| n.children.to_vec()).unwrap_or_default();
    let mut m = d.mutate();
    kids.into_iter().for_each(|k| m.remove_node(k));
}

fn url_parts(u: &Url) -> Vec<String> {
    let port = u.port().map(|p| p.to_string()).unwrap_or_default();
    let name = u.host_str().unwrap_or("").to_string();
    let q = u.query().filter(|q| !q.is_empty()).map(|q| format!("?{q}")).unwrap_or_default();
    let f = u.fragment().filter(|f| !f.is_empty()).map(|f| format!("#{f}")).unwrap_or_default();
    vec![
        u.to_string(),
        format!("{}:", u.scheme()),
        u.username().into(),
        u.password().unwrap_or("").into(),
        if port.is_empty() { name.clone() } else { format!("{name}:{port}") },
        name,
        port,
        u.path().into(),
        q,
        f,
        u.origin().ascii_serialization(),
    ]
}

fn selector_error(s: &str) -> boa_engine::JsError {
    JsNativeError::syntax().with_message(format!("'{s}' is not a valid selector")).into()
}

fn natives(c: &mut Context) -> JsResult<JsObject> {
    let o = JsObject::with_null_proto();
    let list: &[(&str, Native)] = &[
        ("now", |_, _, _| Ok(clock::now().into())),
        ("random", |_, _, _| {
            // Keyed from the random source of the system, a new key for each call.
            Ok(((std::collections::hash_map::RandomState::new().build_hasher().finish() >> 17) as u8).into())
        }),
        ("log", |_, a, c| {
            let (level, t) = (text(a, 0, c)?, text(a, 1, c)?);
            host(|h| {
                if h.log.len() < 500 {
                    h.log.push((level, crate::clip(&t, 2000).to_string()));
                }
            })?;
            Ok(JsValue::undefined())
        }),
        ("root", |_, _, _| doc(|d| id(Some(d.root_node().id)))),
        ("kind", |_, a, _| {
            doc(|d| {
                JsValue::from(match node(a, 0).and_then(|n| d.get_node(n)).map(|n| &n.data) {
                    Some(NodeData::Document(_)) => 9,
                    Some(NodeData::Text(_)) => 3,
                    Some(NodeData::Comment { .. }) => 8,
                    _ => 1,
                })
            })
        }),
        ("tag", |_, a, _| {
            doc(|d| string(node(a, 0).and_then(|n| d.get_node(n)?.element_data()).map_or("", |e| &*e.name.local)))
        }),
        ("ns", |_, a, _| {
            doc(|d| string(node(a, 0).and_then(|n| d.get_node(n)?.element_data()).map_or(HTML, |e| &*e.name.ns)))
        }),
        ("parent", |_, a, _| doc(|d| id(node(a, 0).and_then(|n| d.get_node(n)?.parent)))),
        ("first", |_, a, _| doc(|d| id(node(a, 0).and_then(|n| d.get_node(n)?.children.first().copied())))),
        ("last", |_, a, _| doc(|d| id(node(a, 0).and_then(|n| d.get_node(n)?.children.last().copied())))),
        ("next", |_, a, _| doc(|d| id(live(d, a, 0).and_then(|n| d.mutate().next_sibling_id(n))))),
        ("prev", |_, a, _| doc(|d| id(live(d, a, 0).and_then(|n| d.mutate().previous_sibling_id(n))))),
        ("kids", |_, a, c| {
            let k = doc(|d| node(a, 0).and_then(|n| d.get_node(n)).map(|n| n.children.to_vec()).unwrap_or_default())?;
            ids(k, c)
        }),
        ("within", |_, a, _| {
            doc(|d| node(a, 0).and_then(|n| d.get_node(n)).is_some_and(|n| n.flags.is_in_document()).into())
        }),
        ("make", |_, a, c| {
            let (t, ns) = (text(a, 0, c)?, text(a, 1, c)?);
            doc(|d| id(Some(d.mutate().create_element(tag_name(&t, &ns), vec![]))))
        }),
        ("text", |_, a, c| {
            let t = text(a, 0, c)?;
            doc(|d| id(Some(d.mutate().create_text_node(&t))))
        }),
        ("comment", |_, a, c| {
            let t = text(a, 0, c)?;
            doc(|d| id(Some(d.mutate().create_comment_node(&t))))
        }),
        ("insert", |_, a, _| {
            edit(|d| {
                let (Some(p), Some(k)) = (live(d, a, 0), live(d, a, 1)) else { return };
                let before = live(d, a, 2);
                let mut m = d.mutate();
                if m.parent_id(k).is_some() {
                    m.remove_node(k);
                }
                match before.filter(|b| m.parent_id(*b) == Some(p)) {
                    Some(b) => m.insert_nodes_before(b, &[k]),
                    None => m.append_children(p, &[k]),
                }
            })?;
            Ok(JsValue::undefined())
        }),
        ("remove", |_, a, _| {
            edit(|d| {
                if let Some(n) = live(d, a, 0) {
                    d.mutate().remove_node(n);
                }
            })?;
            Ok(JsValue::undefined())
        }),
        ("clone", |_, a, _| {
            doc(|d| {
                let Some(n) = live(d, a, 0) else { return id(None) };
                let copy = d.mutate().deep_clone_node(n);
                if a.get(1).is_none_or(|v| !v.to_boolean()) {
                    empty(d, copy);
                }
                id(Some(copy))
            })
        }),
        ("data", |_, a, _| {
            doc(|d| {
                string(match node(a, 0).and_then(|n| d.get_node(n)).map(|n| &n.data) {
                    Some(NodeData::Text(t)) => &t.content,
                    Some(NodeData::Comment { contents }) => contents,
                    _ => "",
                })
            })
        }),
        ("setdata", |_, a, c| {
            let t = text(a, 1, c)?;
            edit(|d| {
                if let Some(n) = live(d, a, 0) {
                    d.mutate().set_node_text(n, &t);
                }
            })?;
            Ok(JsValue::undefined())
        }),
        ("textof", |_, a, _| {
            doc(|d| string(&node(a, 0).and_then(|n| d.get_node(n)).map(|n| n.text_content()).unwrap_or_default()))
        }),
        ("settext", |_, a, c| {
            let t = text(a, 1, c)?;
            edit(|d| {
                let Some(n) = live(d, a, 0) else { return };
                empty(d, n);
                if !t.is_empty() {
                    let mut m = d.mutate();
                    let k = m.create_text_node(&t);
                    m.append_children(n, &[k]);
                }
            })?;
            Ok(JsValue::undefined())
        }),
        ("attr", |_, a, c| {
            let k = text(a, 1, c)?;
            doc(|d| maybe(live(d, a, 0).and_then(|n| attr(d, n, &k))))
        }),
        ("attrs", |_, a, c| {
            let v = doc(|d| {
                let list = node(a, 0).and_then(|n| d.get_node(n)).and_then(|n| n.attrs()).unwrap_or(&[]);
                list.iter().flat_map(|x| [x.name.local.to_string(), x.value.clone()]).collect::<Vec<_>>()
            })?;
            strings(v, c)
        }),
        ("setattr", |_, a, c| {
            let (k, v) = (text(a, 1, c)?, text(a, 2, c)?);
            edit(|d| {
                if let Some(n) = live(d, a, 0) {
                    let q = attr_name(d, n, &k);
                    d.mutate().set_attribute(n, q, &v);
                }
            })?;
            Ok(JsValue::undefined())
        }),
        ("delattr", |_, a, c| {
            let k = text(a, 1, c)?;
            edit(|d| {
                if let Some(n) = live(d, a, 0) {
                    let q = attr_name(d, n, &k);
                    d.mutate().clear_attribute(n, q);
                }
            })?;
            Ok(JsValue::undefined())
        }),
        ("html", |_, a, _| {
            doc(|d| {
                let mut s = String::new();
                let kids = node(a, 0).and_then(|n| d.get_node(n)).map(|n| n.children.to_vec()).unwrap_or_default();
                kids.into_iter().for_each(|k| crate::read::html(d, k, &mut s));
                string(&s)
            })
        }),
        ("outer", |_, a, _| {
            doc(|d| {
                let mut s = String::new();
                node(a, 0).into_iter().for_each(|n| crate::read::html(d, n, &mut s));
                string(&s)
            })
        }),
        ("sethtml", |_, a, c| {
            let t = text(a, 1, c)?;
            edit(|d| {
                let Some(n) = live(d, a, 0) else { return };
                empty(d, n);
                d.mutate().set_inner_html(n, &t);
            })?;
            Ok(JsValue::undefined())
        }),
        ("template", |_, a, _| doc(|d| id(live(d, a, 0).and_then(|n| d.mutate().try_template_contents(n))))),
        ("byid", |_, a, c| {
            let k = text(a, 0, c)?;
            doc(|d| id(d.get_element_by_id(&k)))
        }),
        ("query", |_, a, c| {
            let s = text(a, 1, c)?;
            let all = a.get(2).is_some_and(JsValue::to_boolean);
            let found = doc(|d| {
                let Some(n) = live(d, a, 0) else { return Ok(vec![]) };
                if all {
                    d.query_selector_all_in(n, &s).map(|v| v.to_vec()).map_err(|_| ())
                } else {
                    d.query_selector_in(n, &s).map(|v| v.into_iter().collect()).map_err(|_| ())
                }
            })?;
            ids(found.map_err(|()| selector_error(&s))?, c)
        }),
        ("matches", |_, a, c| {
            let s = text(a, 1, c)?;
            let ok = doc(|d| live(d, a, 0).map_or(Ok(false), |n| d.matches_selector(n, &s).map_err(|_| ())))?;
            Ok(ok.map_err(|()| selector_error(&s))?.into())
        }),
        ("closest", |_, a, c| {
            let s = text(a, 1, c)?;
            let ok = doc(|d| live(d, a, 0).map_or(Ok(None), |n| d.closest(n, &s).map_err(|_| ())))?;
            Ok(id(ok.map_err(|()| selector_error(&s))?))
        }),
        ("rect", |_, a, c| {
            let r = laid_out(|d| {
                let r = live(d, a, 0)
                    .filter(|n| d.get_node(*n).is_some_and(|n| n.flags.is_in_document()))
                    .and_then(|n| d.get_client_bounding_rect(n));
                r.map_or([0.0; 4], |r| [r.x, r.y, r.width, r.height])
            })?;
            numbers(&r, c)
        }),
        ("scrolled", |_, a, c| {
            let r = laid_out(|d| match live(d, a, 0).and_then(|n| d.get_node(n)) {
                Some(n) => {
                    let (s, o) = (n.scroll_offset(), n.scrollable_overflow());
                    [s.x, s.y, o.width(), o.height()]
                }
                None => {
                    let s = d.viewport_scroll();
                    [s.x, s.y, 0.0, 0.0]
                }
            })?;
            numbers(&r, c)
        }),
        ("scroll", |_, a, _| {
            laid_out(|d| match live(d, a, 0) {
                Some(n) => d.scroll_to(n, num(a, 1), num(a, 2), ScrollBehavior::Instant),
                None => {
                    let s = d.viewport_scroll();
                    d.scroll_viewport_by(num(a, 1) - s.x, num(a, 2) - s.y);
                }
            })?;
            Ok(JsValue::undefined())
        }),
        ("into", |_, a, _| {
            laid_out(|d| {
                if let Some(n) = live(d, a, 0) {
                    d.scroll_into_view(
                        n,
                        ScrollBehavior::Instant,
                        ScrollLogicalPosition::Start,
                        ScrollLogicalPosition::Nearest,
                    );
                }
            })?;
            Ok(JsValue::undefined())
        }),
        ("at", |_, a, _| laid_out(|d| id(d.element_from_point(num(a, 0) as f32, num(a, 1) as f32)))),
        ("style", |_, a, c| {
            let k = text(a, 1, c)?;
            laid_out(|d| string(&live(d, a, 0).map(|n| d.resolved_style_value(n, &k)).unwrap_or_default()))
        }),
        ("focus", |_, a, _| {
            edit(|d| live(d, a, 0).is_some_and(|n| d.get_focussed_node_id() != Some(n) && d.set_focus_to(n)).into())
        }),
        ("blur", |_, _, _| {
            edit(BaseDocument::clear_focus)?;
            Ok(JsValue::undefined())
        }),
        ("active", |_, _, _| doc(|d| id(d.get_focussed_node_id()))),
        ("click", |_, a, _| {
            edit(|d| {
                if let Some(n) = live(d, a, 0) {
                    let mut e = crate::page::click_event(n, 0.0, 0.0, (0.0, 0.0));
                    d.handle_dom_event(&mut e, false);
                }
            })?;
            Ok(JsValue::undefined())
        }),
        ("submit", |_, a, _| {
            host(|h| h.submit = node(a, 0))?;
            Ok(JsValue::undefined())
        }),
        ("value", |_, a, _| {
            doc(|d| {
                maybe(
                    node(a, 0)
                        .and_then(|n| d.get_node(n)?.element_data()?.text_input_data())
                        .map(|t| t.editor.text().to_string()),
                )
            })
        }),
        ("setvalue", |_, a, c| {
            let t = text(a, 1, c)?;
            edit(|d| {
                let Some(n) = live(d, a, 0) else { return };
                if d.get_node(n).and_then(|n| n.element_data()).is_some_and(|e| e.text_input_data().is_some()) {
                    crate::page::set_value(d, n, &t);
                } else {
                    // Not in the page yet: the attribute becomes the value when it gets there.
                    let q = attr_name(d, n, "value");
                    d.mutate().set_attribute(n, q, &t);
                }
            })?;
            Ok(JsValue::undefined())
        }),
        ("checked", |_, a, _| {
            doc(|d| {
                let now = node(a, 0).and_then(|n| d.get_node(n)?.element_data()?.checkbox_input_checked());
                now.unwrap_or_else(|| live(d, a, 0).is_some_and(|n| attr(d, n, "checked").is_some())).into()
            })
        }),
        ("setchecked", |_, a, _| {
            let on = a.get(1).is_some_and(JsValue::to_boolean);
            edit(|d| {
                let Some(n) = live(d, a, 0) else { return };
                match d.get_node_mut(n).and_then(|n| n.element_data_mut()) {
                    Some(e) if e.checkbox_input_checked().is_some() => e.set_checkbox_input_checked(on),
                    _ => {
                        let q = attr_name(d, n, "checked");
                        if on { d.mutate().set_attribute(n, q, "") } else { d.mutate().clear_attribute(n, q) }
                    }
                }
            })?;
            Ok(JsValue::undefined())
        }),
        ("url", |_, a, c| {
            let (u, b) = (text(a, 0, c)?, text(a, 1, c)?);
            let parsed = match Url::parse(&b) {
                Ok(b) => b.join(&u),
                Err(_) => Url::parse(&u),
            };
            parsed.map_or(Ok(JsValue::null()), |u| strings(url_parts(&u), c))
        }),
        ("seturl", |_, a, c| {
            let (u, k, v) = (text(a, 0, c)?, text(a, 1, c)?, text(a, 2, c)?);
            let Ok(mut u) = Url::parse(&u) else { return Ok(JsValue::null()) };
            match k.as_str() {
                "href" => match Url::parse(&v) {
                    Ok(n) => u = n,
                    Err(_) => return Ok(JsValue::null()),
                },
                "pathname" => u.set_path(&v),
                "search" => u.set_query(Some(v.trim_start_matches('?')).filter(|q| !q.is_empty())),
                "hash" => u.set_fragment(Some(v.trim_start_matches('#')).filter(|f| !f.is_empty())),
                "host" | "hostname" => {
                    let _ = u.set_host(v.split(':').next());
                }
                "port" => {
                    let _ = u.set_port(v.parse().ok());
                }
                "protocol" => {
                    let _ = u.set_scheme(v.trim_end_matches(':'));
                }
                _ => {}
            }
            strings(url_parts(&u), c)
        }),
        ("here", |_, _, _| host(|h| string(h.here.as_str()))),
        ("go", |_, a, c| {
            let u = text(a, 0, c)?;
            host(|h| {
                if let Ok(u) = h.here.join(&u) {
                    h.go = Some(u.to_string());
                }
            })?;
            Ok(JsValue::undefined())
        }),
        ("move", |_, a, c| {
            // history.pushState: only within the same origin, or a page could pretend to be another.
            let u = text(a, 0, c)?;
            let ok = host(|h| match Url::parse(&u) {
                Ok(u) if u.origin() == h.here.origin() || h.here.scheme() == "about" => {
                    h.here = u;
                    true
                }
                _ => false,
            })?;
            if ok {
                Ok(JsValue::undefined())
            } else {
                Err(JsNativeError::error().with_message("SecurityError: another origin").into())
            }
        }),
        ("view", |_, _, c| {
            let v = host(|h| h.view)?;
            numbers(&[v.0, v.1, v.2, f64::from(u8::from(v.3))], c)
        }),
        ("cookie", |_, _, _| {
            let o = host(|h| h.outside.clone())?;
            Ok(string(&o.cookies()))
        }),
        ("setcookie", |_, a, c| {
            let t = text(a, 0, c)?;
            host(|h| h.outside.clone())?.set_cookie(&t);
            Ok(JsValue::undefined())
        }),
        ("load", |_, a, c| {
            let (s, k) = (usize::from(text(a, 0, c)? == "session"), text(a, 1, c)?);
            host(|h| maybe(h.stores[s].get(&k).cloned()))
        }),
        ("keep", |_, a, c| {
            let (s, k) = (usize::from(text(a, 0, c)? == "session"), text(a, 1, c)?);
            let v = if a.get(2).is_none_or(JsValue::is_null) { None } else { Some(text(a, 2, c)?) };
            host(|h| match v {
                Some(v) if h.stores[s].len() < 2000 && v.len() < 5_000_000 => {
                    h.stores[s].insert(k, v);
                }
                Some(_) => {}
                None => {
                    h.stores[s].remove(&k);
                }
            })?;
            Ok(JsValue::undefined())
        }),
        ("keys", |_, a, c| {
            let s = usize::from(text(a, 0, c)? == "session");
            let k: Vec<String> = host(|h| h.stores[s].keys().cloned().collect())?;
            strings(k, c)
        }),
        ("fetch", |_, a, c| {
            let (method, u, body) = (text(a, 0, c)?, text(a, 1, c)?, text(a, 2, c)?);
            let mut headers = vec![];
            if let Some(h) = a.get(3).and_then(JsValue::as_object) {
                let h = JsArray::from_object(h.clone())?;
                let n = h.length(c)?;
                for i in (0..n).step_by(2) {
                    let (k, v) = (h.at(i as i64, c)?.to_string(c)?, h.at(i as i64 + 1, c)?.to_string(c)?);
                    headers.push((k.to_std_string_lossy(), v.to_std_string_lossy()));
                }
            }
            let fail = |s: String| boa_engine::JsError::from(JsNativeError::error().with_message(s));
            let url = Url::parse(&u).map_err(|e| fail(e.to_string()))?;
            let out = host(|h| h.outside.clone())?;
            let r = out.load(Request { method, url, body, headers }).map_err(fail)?;
            let v = vec![JsValue::from(r.status), string(&r.mime), string(&r.url), string(&r.text)];
            Ok(JsArray::from_iter(v, c).into())
        }),
    ];
    for (name, f) in list {
        let f = FunctionObjectBuilder::new(c.realm(), NativeFunction::from_fn_ptr(*f)).name(js_string!(*name)).build();
        o.set(JsString::from(*name), f, false, c)?;
    }
    Ok(o)
}

/// Loads `import`ed files through the policy, each one once.
#[derive(Default)]
struct Modules(RefCell<HashMap<String, Module>>);

impl ModuleLoader for Modules {
    async fn load_imported_module(
        self: Rc<Self>,
        from: Referrer,
        request: ModuleRequest,
        context: &RefCell<&mut Context>,
    ) -> JsResult<Module> {
        let spec = request.specifier().to_std_string_lossy();
        let fail = |s: String| boa_engine::JsError::from(JsNativeError::typ().with_message(s));
        let base = match from.path().and_then(|p| Url::parse(&p.to_string_lossy()).ok()) {
            Some(u) => u,
            None => host(|h| h.here.clone())?,
        };
        if !spec.starts_with(['.', '/']) && !spec.contains("://") {
            return Err(fail(format!("Cannot find module '{spec}'. Names without a path need a bundler.")));
        }
        let url = base.join(&spec).map_err(|e| fail(e.to_string()))?;
        if let Some(m) = self.0.borrow().get(url.as_str()) {
            return Ok(m.clone());
        }
        let out = host(|h| h.outside.clone())?;
        let got = out
            .load(Request { method: "GET".into(), url: url.clone(), body: String::new(), headers: vec![] })
            .map_err(fail)?;
        if got.status >= 400 {
            return Err(fail(format!("{url} answered {}", got.status)));
        }
        let c = &mut context.borrow_mut();
        let m = if got.mime.contains("json") {
            Module::parse_json(JsString::from(got.text.as_str()), c)?
        } else {
            Module::parse(Source::from_bytes(got.text.as_bytes()).with_path(Path::new(url.as_str())), None, c)?
        };
        self.0.borrow_mut().insert(url.to_string(), m.clone());
        Ok(m)
    }

    fn init_import_meta(self: Rc<Self>, meta: &JsObject, module: &Module, c: &mut Context) {
        let u = module.path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let _ = meta.set(js_string!("url"), JsString::from(u.as_str()), false, c);
    }
}

/// What a round of scripts asked for.
#[derive(Default)]
pub struct Wishes {
    pub log: Vec<(String, String)>,
    pub go: Option<String>,
    pub submit: Option<NodeId>,
    pub here: Option<Url>,
}

pub struct Js {
    ctx: Context,
    hooks: JsObject,
    host: Option<Host>,
}

impl Js {
    pub fn new(doc: Doc, here: Url, view: (f64, f64, f64, bool), outside: Rc<dyn Outside>) -> Result<Self, String> {
        let mut ctx =
            ContextBuilder::default().module_loader(Rc::new(Modules::default())).build().map_err(|e| e.to_string())?;
        let l = ctx.runtime_limits_mut();
        // A page that loops for ever gets an error instead of the processor.
        l.set_loop_iteration_limit(40_000_000);
        l.set_recursion_limit(if cfg!(target_arch = "wasm32") { 350 } else { 700 });
        let host = Host {
            doc,
            here,
            view,
            outside,
            log: vec![],
            stale: true,
            go: None,
            submit: None,
            stores: Default::default(),
        };
        let mut js = Js { ctx, hooks: JsObject::with_null_proto(), host: Some(host) };
        let hooks = js.within(|c| {
            let n = natives(c)?;
            let make = c.eval(Source::from_bytes(include_str!("dom.js")))?;
            let make = make.as_callable().ok_or_else(|| JsNativeError::typ().with_message("dom.js"))?;
            make.call(&JsValue::undefined(), &[n.into()], c)
        });
        js.hooks = hooks.map_err(|e| e.to_string())?.as_object().ok_or("dom.js returned nothing")?.clone();
        Ok(js)
    }

    fn within<R>(&mut self, f: impl FnOnce(&mut Context) -> R) -> R {
        HOST.with(|h| *h.borrow_mut() = self.host.take());
        let r = f(&mut self.ctx);
        self.host = HOST.with(|h| h.borrow_mut().take());
        r
    }

    pub fn set_view(&mut self, view: (f64, f64, f64, bool)) {
        if let Some(h) = &mut self.host {
            h.view = view;
        }
    }

    pub fn stale(&mut self) {
        if let Some(h) = &mut self.host {
            h.stale = true;
        }
    }

    pub fn wishes(&mut self) -> Wishes {
        let Some(h) = &mut self.host else { return Wishes::default() };
        Wishes { log: std::mem::take(&mut h.log), go: h.go.take(), submit: h.submit.take(), here: Some(h.here.clone()) }
    }

    fn hook(&mut self, name: &'static str, args: &[JsValue]) -> Option<JsValue> {
        let o = self.hooks.clone();
        let r = self.within(|c| {
            let f = o.get(JsString::from(name), c)?;
            let r = match f.as_callable() {
                Some(f) => f.call(&JsValue::undefined(), args, c),
                None => Ok(JsValue::undefined()),
            };
            c.run_jobs()?;
            r
        });
        r.map_err(|e| self.fault(&e.to_string())).ok()
    }

    fn fault(&mut self, e: &str) {
        if let Some(h) = &mut self.host {
            h.log.push(("error".into(), crate::clip(e, 2000).to_string()));
        }
    }

    /// Runs one script. `path` is its address, for messages and imports.
    pub fn run(&mut self, element: NodeId, code: &str, path: &str, module: bool) {
        self.hook("running", &[id((!module).then_some(element))]);
        let r = self.within(|c| {
            let src = Source::from_bytes(code.as_bytes()).with_path(Path::new(path));
            if module {
                let m = Module::parse(src, None, c)?;
                let p = m.load_link_evaluate(c);
                c.run_jobs()?;
                if let boa_engine::builtins::promise::PromiseState::Rejected(e) = p.state() {
                    return Err(boa_engine::JsError::from_opaque(e));
                }
            } else {
                c.eval(src)?;
                c.run_jobs()?;
            }
            Ok(())
        });
        if let Err(e) = r {
            self.fault(&e.to_string());
        }
        self.hook("running", &[id(None)]);
    }

    pub fn stage(&mut self, s: &'static str) {
        self.hook("stage", &[string(s)]);
    }

    pub fn loaded(&mut self, n: NodeId, ok: bool) {
        self.hook("loaded", &[id(Some(n)), ok.into()]);
    }

    pub fn hears(&mut self, event: &str) -> bool {
        self.hook("hears", &[string(event)]).is_some_and(|v| v.to_boolean())
    }

    /// Dispatches an event. Returns (default prevented, propagation stopped).
    pub fn fire(&mut self, target: Option<NodeId>, name: &str, kind: &str, init: &serde_json::Value) -> (bool, bool) {
        let init = self.within(|c| JsValue::from_json(init, c)).unwrap_or_default();
        let r = self
            .hook("fire", &[id(target), string(name), string(kind), init])
            .and_then(|v| v.as_number())
            .unwrap_or(0.0) as u8;
        (r & 1 != 0, r & 2 != 0)
    }

    /// Runs what is due and says when the next timer is, in milliseconds on the page clock.
    pub fn tick(&mut self) -> Option<f64> {
        self.hook("tick", &[]);
        self.next()
    }

    pub fn next(&mut self) -> Option<f64> {
        self.hook("next", &[]).and_then(|v| v.as_number()).filter(|n| n.is_finite())
    }
}
