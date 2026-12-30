//! One open page: its tree, its layout, its scripts, and what a mouse and a keyboard do to it.

use crate::clock;
use crate::js::{Js, NoOutside, Outside};
use crate::queue::{Go, Queue, Wanted, Ways};
use anyrender::{ImageRenderer, PaintScene};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{
    BaseDocument, Document, DocumentConfig, EventDriver, EventHandler, FontContext, NodeId, ScrollBehavior,
    ScrollLogicalPosition,
};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::SmolStr;
use blitz_traits::events::{
    BlitzKeyEvent, BlitzPointerEvent, BlitzPointerId, BlitzWheelDelta, BlitzWheelEvent, DomEvent, DomEventData,
    EventDispatchSource, EventState, KeyState, MouseEventButton, MouseEventButtons, PointerCoords, UiEvent,
};
use blitz_traits::shell::{ColorScheme, Viewport};
use keyboard_types::{Code, Key, Location, Modifiers, NamedKey};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::str::FromStr;
use std::sync::Arc;
use url::Url;

/// Size of the view in CSS pixels, and how it is drawn.
#[derive(Clone)]
pub struct View {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub dark: bool,
    /// Fonts to use instead of those of the system.
    pub fonts: Option<FontContext>,
}

impl Default for View {
    fn default() -> Self {
        Self { width: 1280, height: 800, scale: 1.0, dark: false, fonts: None }
    }
}

/// A picture of the page: four bytes per pixel, red, green, blue and opacity.
#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Frame {
    /// The part that starts at (x, y), in pixels of the picture.
    pub fn crop(&self, x: i64, y: i64, w: u32, h: u32) -> Frame {
        let x = x.clamp(0, i64::from(self.width)) as u32;
        let y = y.clamp(0, i64::from(self.height)) as u32;
        let (w, h) = (w.min(self.width - x), h.min(self.height - y));
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for row in y..y + h {
            let at = ((row * self.width + x) * 4) as usize;
            pixels.extend_from_slice(&self.pixels[at..at + (w * 4) as usize]);
        }
        Frame { width: w, height: h, pixels }
    }

    pub fn png(&self) -> Vec<u8> {
        let mut out = vec![];
        if self.width == 0 || self.height == 0 {
            return out;
        }
        let mut e = png::Encoder::new(&mut out, self.width, self.height);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.set_compression(png::Compression::Fast);
        if let Ok(mut w) = e.write_header() {
            let _ = w.write_image_data(&self.pixels);
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Note {
    /// log, warn, error, dialog or load
    pub level: String,
    pub text: String,
}

pub struct Script {
    pub node: NodeId,
    /// Address, or nothing for a script in the page itself.
    pub src: Option<Url>,
    pub code: String,
    pub module: bool,
    late: bool,
}

pub struct Page {
    doc: Rc<RefCell<BaseDocument>>,
    pub url: Url,
    view: View,
    queue: Arc<Queue>,
    ways: Arc<Ways>,
    js: Option<Js>,
    scripts_seen: HashSet<NodeId>,
    painter: Option<(u32, u32, VelloCpuImageRenderer)>,
    pub notes: Vec<Note>,
    /// Numbers the agent uses for things it can click.
    pub(crate) refs: Vec<NodeId>,
    /// Pictures that are too far down to load yet. They come when they scroll into view.
    #[cfg_attr(not(feature = "net"), allow(dead_code))]
    pub(crate) deferred: Vec<Wanted>,
}

/// The address of a picture without its query, so that the same picture is one key.
pub(crate) fn image_key(u: &Url) -> String {
    let mut k = u.clone();
    k.set_query(None);
    k.set_fragment(None);
    k.to_string()
}

/// Whether an address names a picture.
#[cfg_attr(not(feature = "net"), allow(dead_code))]
pub(crate) fn is_image(u: &Url) -> bool {
    matches!(
        u.path().rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "svg" | "ico" | "bmp"
    )
}

pub(crate) fn click_event(target: NodeId, x: f32, y: f32, scroll: (f64, f64)) -> DomEvent {
    DomEvent::new(target, DomEventData::Click(pointer(x, y, scroll, false)), EventDispatchSource::UserAgent)
}

fn pointer(x: f32, y: f32, scroll: (f64, f64), down: bool) -> BlitzPointerEvent {
    BlitzPointerEvent {
        id: BlitzPointerId::MOUSE,
        is_primary: true,
        coords: PointerCoords {
            page_x: x + scroll.0 as f32,
            page_y: y + scroll.1 as f32,
            screen_x: x,
            screen_y: y,
            client_x: x,
            client_y: y,
        },
        button: MouseEventButton::Main,
        buttons: if down { MouseEventButtons::Primary } else { MouseEventButtons::None },
        mods: Modifiers::empty(),
        details: Default::default(),
        element: Default::default(),
        active_pointers: Default::default(),
    }
}

pub(crate) fn set_value(d: &mut BaseDocument, n: NodeId, text: &str) {
    d.with_text_input(n, |mut e| {
        e.select_all();
        if text.is_empty() {
            e.delete_selection();
        } else {
            e.insert_or_replace_selection(text);
        }
    });
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Hands the events of the engine to the scripts of the page.
struct ToScripts<'a>(&'a mut Js);

fn key_code(k: &Key) -> u32 {
    match k {
        Key::Named(NamedKey::Enter) => 13,
        Key::Named(NamedKey::Escape) => 27,
        Key::Named(NamedKey::Backspace) => 8,
        Key::Named(NamedKey::Tab) => 9,
        Key::Named(NamedKey::ArrowLeft) => 37,
        Key::Named(NamedKey::ArrowUp) => 38,
        Key::Named(NamedKey::ArrowRight) => 39,
        Key::Named(NamedKey::ArrowDown) => 40,
        Key::Named(NamedKey::Delete) => 46,
        Key::Character(c) => c.chars().next().map_or(0, |c| c.to_ascii_uppercase() as u32),
        _ => 0,
    }
}

impl EventHandler for ToScripts<'_> {
    fn handle_event(
        &mut self,
        _chain: &[NodeId],
        event: &mut DomEvent,
        doc: &mut dyn Document,
        state: &mut EventState,
    ) {
        let name = event.name();
        let target = event.target;
        // A checkbox changes before its click is announced: handlers read the new value.
        let toggled = if name == "click" { toggle(doc, target) } else { None };
        let mut prevented = false;
        if self.0.hears(name) {
            let (kind, mut init) = match &event.data {
                DomEventData::PointerMove(p)
                | DomEventData::PointerDown(p)
                | DomEventData::PointerUp(p)
                | DomEventData::PointerEnter(p)
                | DomEventData::PointerLeave(p)
                | DomEventData::PointerOver(p)
                | DomEventData::PointerOut(p)
                | DomEventData::PointerCancel(p)
                | DomEventData::Click(p)
                | DomEventData::ContextMenu(p) => ("PointerEvent", mouse(p)),
                DomEventData::MouseMove(p)
                | DomEventData::MouseDown(p)
                | DomEventData::MouseUp(p)
                | DomEventData::MouseEnter(p)
                | DomEventData::MouseLeave(p)
                | DomEventData::MouseOver(p)
                | DomEventData::MouseOut(p)
                | DomEventData::DoubleClick(p) => ("MouseEvent", mouse(p)),
                DomEventData::KeyDown(k) | DomEventData::KeyUp(k) | DomEventData::KeyPress(k) => {
                    let m = k.modifiers;
                    let code = key_code(&k.key);
                    (
                        "KeyboardEvent",
                        json!({"key": k.key.to_string(), "code": k.code.to_string(), "keyCode": code, "which": code, "repeat": k.is_auto_repeating, "ctrlKey": m.contains(Modifiers::CONTROL), "shiftKey": m.contains(Modifiers::SHIFT), "altKey": m.contains(Modifiers::ALT), "metaKey": m.contains(Modifiers::META)}),
                    )
                }
                DomEventData::Wheel(w) => {
                    let (x, y) = match w.delta {
                        BlitzWheelDelta::Lines(x, y) => (x * 20.0, y * 20.0),
                        BlitzWheelDelta::Pixels(x, y) => (x, y),
                    };
                    ("WheelEvent", json!({"deltaX": -x, "deltaY": -y}))
                }
                DomEventData::Input(_) => ("InputEvent", json!({"inputType": "insertText"})),
                DomEventData::Focus(_)
                | DomEventData::Blur(_)
                | DomEventData::FocusIn(_)
                | DomEventData::FocusOut(_) => ("FocusEvent", json!({})),
                _ => ("Event", json!({})),
            };
            init["bubbles"] = event.bubbles.into();
            init["cancelable"] = event.cancelable.into();
            init["isTrusted"] = true.into();
            let (no, stop) = self.0.fire(Some(target), name, kind, &init);
            prevented = no;
            if no {
                state.prevent_default();
            }
            if stop {
                state.stop_propagation();
            }
            state.request_redraw();
        }
        // The engine sends forms without telling anyone, so scripts are asked here.
        let enter = matches!(&event.data, DomEventData::KeyDown(k) if k.key == Key::Named(NamedKey::Enter));
        if let DomEventData::KeyDown(k) = &event.data
            && !prevented
            && (enter || k.text.is_some())
            && self.0.hears("keypress")
        {
            let init = json!({"key": k.key.to_string(), "keyCode": key_code(&k.key), "charCode": key_code(&k.key), "bubbles": true, "cancelable": true, "isTrusted": true});
            if self.0.fire(Some(target), "keypress", "KeyboardEvent", &init).0 {
                prevented = true;
                state.prevent_default();
            }
        }
        if (name == "click" || enter)
            && !prevented
            && toggled.is_none()
            && let Some(form) = form_of(doc, target, enter)
            && self.0.hears("submit")
            && self
                .0
                .fire(
                    Some(form),
                    "submit",
                    "SubmitEvent",
                    &json!({"bubbles": true, "cancelable": true, "isTrusted": true}),
                )
                .0
        {
            state.prevent_default();
        }
        match toggled {
            Some((n, before)) if prevented => {
                if let Some(e) = doc.inner_mut().get_node_mut(n).and_then(|n| n.element_data_mut()) {
                    e.set_checkbox_input_checked(before);
                }
            }
            Some((n, _)) => {
                // The engine would switch it a second time.
                state.prevent_default();
                for e in ["input", "change"] {
                    self.0.fire(Some(n), e, "Event", &json!({"bubbles": true, "isTrusted": true}));
                }
            }
            None => {}
        }
    }
}

fn mouse(p: &BlitzPointerEvent) -> Value {
    let c = &p.coords;
    json!({"clientX": c.client_x, "clientY": c.client_y, "pageX": c.page_x, "pageY": c.page_y, "x": c.client_x, "y": c.client_y, "screenX": c.screen_x, "screenY": c.screen_y, "button": 0, "buttons": u8::from(p.buttons.contains(MouseEventButtons::Primary)), "detail": 1})
}

/// The form that is sent by a click on this element, or by Enter in it.
fn form_of(doc: &mut dyn Document, target: NodeId, enter: bool) -> Option<NodeId> {
    let d = doc.inner();
    let at = crate::mark::element(&d, target)?;
    let senders = if enter {
        "input"
    } else {
        "button:not([type=button]):not([type=reset]), input[type=submit], input[type=image]"
    };
    let from = d.closest(at, senders).ok().flatten()?;
    let a = |k: &str| crate::mark::attr(&d, from, k);
    if a("disabled").is_some() {
        return None;
    }
    match a("form") {
        Some(id) => d.get_element_by_id(&id),
        None => d.closest(from, "form").ok().flatten(),
    }
}

/// Switches the checkbox or radio button that was clicked. Returns it with its earlier state.
fn toggle(doc: &mut dyn Document, target: NodeId) -> Option<(NodeId, bool)> {
    let mut d = doc.inner_mut();
    let e = d.get_node(target)?.element_data()?;
    let before = e.checkbox_input_checked()?;
    if e.has_attr(blitz_dom::LocalName::from("disabled")) {
        return None;
    }
    let radio = e.attr(blitz_dom::LocalName::from("type")) == Some("radio");
    let set = e.attr(blitz_dom::LocalName::from("name")).unwrap_or("").to_string();
    if radio {
        d.toggle_radio(set, target);
    }
    d.get_node_mut(target)?.element_data_mut()?.set_checkbox_input_checked(radio || !before);
    Some((target, before))
}

impl Page {
    /// Parses a page. Nothing is loaded yet: see [`Page::wanted`].
    pub fn new(html: &str, url: Url, view: View) -> Self {
        let (queue, ways) = (Arc::new(Queue::default()), Arc::new(Ways::default()));
        let config = DocumentConfig {
            viewport: Some(viewport(&view)),
            base_url: Some(url.to_string()),
            net_provider: Some(queue.clone()),
            navigation_provider: Some(ways.clone()),
            html_parser_provider: Some(Arc::new(HtmlProvider)),
            font_ctx: view.fonts.clone(),
            ..Default::default()
        };
        let doc: BaseDocument = HtmlDocument::from_html(html, config).into();
        Page {
            doc: Rc::new(RefCell::new(doc)),
            url,
            view,
            queue,
            ways,
            js: None,
            scripts_seen: HashSet::new(),
            painter: None,
            notes: vec![],
            refs: vec![],
            deferred: vec![],
        }
    }

    /// Turns whatever came over the network into a page: HTML as it is, text and pictures wrapped.
    pub fn from_bytes(bytes: &[u8], mime: &str, url: Url, view: View) -> Self {
        let mime = mime.to_lowercase();
        let start = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).trim_start().to_lowercase();
        if mime.starts_with("image/") && !mime.contains("svg") {
            let html = format!(
                "<title>{0}</title><body style='margin:0;background:#1d1d1e;display:flex;justify-content:center'><img src='{0}' style='max-width:100%'>",
                escape(url.as_str())
            );
            return Self::new(&html, url, view);
        }
        let text = String::from_utf8_lossy(bytes);
        if mime.contains("html")
            || mime.contains("xml") && !mime.contains("svg")
            || mime.is_empty() && start.starts_with('<')
        {
            return Self::new(&text, url, view);
        }
        let html = format!(
            "<title>{}</title><body style='margin:16px'><pre style='white-space:pre-wrap;font-size:13px;line-height:1.5'>{}</pre>",
            escape(url.path()),
            escape(crate::clip(&text, 2_000_000))
        );
        Self::new(&html, url, view)
    }

    /// A page of our own, for errors.
    pub fn message(title: &str, text: &str, url: Url, view: View) -> Self {
        let html = format!(
            "<!doctype html><meta name='color-scheme' content='light dark'><title>{0}</title><body style='margin:0;min-height:100vh;display:grid;place-content:center;font:15px/1.55 system-ui,sans-serif;color:{2};background:{3}'><div style='max-width:460px;padding:24px'><h1 style='font-size:20px;margin:0 0 8px;font-weight:600'>{0}</h1><p style='margin:0'>{1}</p></div>",
            escape(title),
            escape(text),
            if view.dark { "#ececee" } else { "#15161c" },
            if view.dark { "#131314" } else { "#fdfdfe" }
        );
        Self::new(&html, url, view)
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    pub(crate) fn doc(&self) -> std::cell::Ref<'_, BaseDocument> {
        self.doc.borrow()
    }

    pub(crate) fn doc_mut(&self) -> std::cell::RefMut<'_, BaseDocument> {
        self.doc.borrow_mut()
    }

    /// Files the page waits for: style sheets, pictures and fonts.
    pub fn wanted(&self) -> Vec<Wanted> {
        self.queue.take()
    }

    /// Every picture the page names, so that a request can be told apart from a style sheet.
    pub fn image_urls(&self) -> HashSet<String> {
        let mut out = HashSet::new();
        let d = self.doc();
        let Ok(all) = d.query_selector_all("img") else { return out };
        for n in all {
            let Some(x) = d.get_node(n) else { continue };
            let src = x.attr(blitz_dom::LocalName::from("src")).unwrap_or("");
            let set = x.attr(blitz_dom::LocalName::from("srcset")).unwrap_or("");
            [src, set].iter().filter(|s| !s.is_empty()).for_each(|s| {
                if s.contains(',') {
                    s.split(',').for_each(|p| {
                        if let Some(c) = p.split_whitespace().next()
                            && let Ok(u) = self.url.join(c)
                        {
                            out.insert(image_key(&u));
                        }
                    });
                } else if let Ok(u) = self.url.join(s) {
                    out.insert(image_key(&u));
                }
            });
        }
        out
    }

    /// The one picture from a `srcset` that this view would use.
    fn chosen(set: &str, view_w: f32, dpr: f32) -> Option<String> {
        let mut by_w: Option<(f32, &str)> = None;
        let mut by_x: Option<(f32, &str)> = None;
        let mut any: Option<&str> = None;
        for part in set.split(',') {
            let mut it = part.split_whitespace();
            let url = it.next()?;
            any = Some(url);
            let d = it.next().unwrap_or("");
            if let Some(w) = d.strip_suffix('w').and_then(|w| w.parse::<f32>().ok())
                && w >= view_w
                && by_w.is_none_or(|(b, _)| w < b)
            {
                by_w = Some((w, url));
            } else if let Some(x) = d.strip_suffix('x').and_then(|x| x.parse::<f32>().ok())
                && by_x.is_none_or(|(b, _)| (x - dpr).abs() < (b - dpr).abs())
            {
                by_x = Some((x, url));
            }
        }
        by_w.map(|(_, u)| u).or(by_x.map(|(_, u)| u)).or(any).map(str::to_string)
    }

    /// Pictures close enough to the view to be worth loading now. A browser does the same, which is
    /// why a long article does not wait for every picture in it.
    pub fn near_images(&self) -> HashSet<String> {
        let mut out = HashSet::new();
        let (h, w) = (self.view.height as f32, self.view.width as f32 * self.view.scale);
        let list: Vec<(NodeId, String, String)> = {
            let d = self.doc();
            d.query_selector_all("img")
                .map(|v| v.to_vec())
                .unwrap_or_default()
                .into_iter()
                .filter_map(|n| {
                    let x = d.get_node(n)?;
                    Some((
                        n,
                        x.attr(blitz_dom::LocalName::from("src")).unwrap_or("").to_string(),
                        x.attr(blitz_dom::LocalName::from("srcset")).unwrap_or("").to_string(),
                    ))
                })
                .collect()
        };
        for (n, src, set) in list {
            let near = self.rect(n).is_some_and(|r| r[3] > 0.0 && r[1] < h * 1.6 && r[1] + r[3] > -h * 0.6);
            if !near {
                continue;
            }
            // One size, not every size: a `srcset` lists the same picture several times.
            let pick = if set.contains(',') { Self::chosen(&set, w, self.view.scale) } else { None };
            let pick = pick.as_deref().unwrap_or(src.as_str());
            if !pick.is_empty()
                && let Ok(u) = self.url.join(pick)
            {
                out.insert(image_key(&u));
            }
        }
        out
    }

    /// Where a click, a form or a script wants to go.
    pub fn take_way(&mut self) -> Option<Go> {
        self.ways.take()
    }

    pub fn title(&self) -> String {
        let d = self.doc();
        d.find_title_node()
            .map(|n| n.text_content().split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default()
    }

    pub fn layout(&mut self) {
        let t = std::time::Instant::now();
        self.doc_mut().resolve(clock::now() / 1000.0);
        if std::env::var_os("CAIUS_TRACE").is_some() {
            eprintln!("trace: style and layout {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
        }
    }

    pub fn resize(&mut self, width: u32, height: u32, scale: f32) {
        if (self.view.width, self.view.height) == (width, height) && self.view.scale == scale {
            return;
        }
        (self.view.width, self.view.height, self.view.scale) = (width.max(1), height.max(1), scale);
        self.apply_view();
        if self.js.is_some() {
            self.fire_window("resize");
        }
    }

    pub fn set_dark(&mut self, dark: bool) {
        self.view.dark = dark;
        self.apply_view();
    }

    fn apply_view(&mut self) {
        self.doc_mut().set_viewport(viewport(&self.view));
        let v = self.js_view();
        if let Some(js) = &mut self.js {
            js.set_view(v);
            js.stale();
        }
        self.layout();
    }

    fn js_view(&self) -> (f64, f64, f64, bool) {
        (f64::from(self.view.width), f64::from(self.view.height), f64::from(self.view.scale), self.view.dark)
    }

    /// Draws what is in view.
    pub fn frame(&mut self) -> Frame {
        self.layout();
        let (w, h) = (
            (self.view.width as f32 * self.view.scale).round() as u32,
            (self.view.height as f32 * self.view.scale).round() as u32,
        );
        let (w, h) = (w.clamp(1, 16_000), h.clamp(1, 32_000));
        let scale = f64::from(self.view.scale);
        let mut pixels = vec![];
        let doc = self.doc.clone();
        let p = match &mut self.painter {
            Some((pw, ph, p)) if (*pw, *ph) == (w, h) => {
                p.reset();
                p
            }
            slot => &mut slot.insert((w, h, VelloCpuImageRenderer::new(w, h))).2,
        };
        let back = if self.view.dark
            && doc
                .borrow()
                .try_root_element()
                .is_some_and(|r| r.attr(blitz_dom::LocalName::from("data-dark")).is_some())
        {
            [19, 19, 20]
        } else {
            [255, 255, 255]
        };
        p.render_to_vec(
            |scene| {
                let full = peniko::kurbo::Rect::new(0.0, 0.0, f64::from(w), f64::from(h));
                let color = peniko::Color::from_rgb8(back[0], back[1], back[2]);
                scene.fill(
                    peniko::Fill::NonZero,
                    peniko::kurbo::Affine::IDENTITY,
                    color,
                    None,
                    &full,
                    Default::default(),
                );
                blitz_paint::paint_scene(scene, &mut doc.borrow_mut(), scale, w, h, 0, 0);
            },
            &mut pixels,
        );
        Frame { width: w, height: h, pixels }
    }

    /// Height of the whole page in CSS pixels.
    pub fn full_height(&self) -> u32 {
        let d = self.doc();
        let Some(r) = d.try_root_element() else { return self.view.height };
        (f64::from(r.final_layout().size.height).max(r.scrollable_overflow().height())).ceil().clamp(1.0, 20_000.0)
            as u32
    }

    /// Draws the page from top to bottom, at most `most` pixels high.
    pub fn frame_full(&mut self, most: u32) -> Frame {
        self.layout();
        let (old, at) = (self.view.height, self.scroll());
        self.scroll_to(0.0);
        self.view.height = self.full_height().clamp(old, most.max(old));
        self.doc_mut().set_viewport(viewport(&self.view));
        let f = self.frame();
        self.view.height = old;
        self.doc_mut().set_viewport(viewport(&self.view));
        self.layout();
        self.scroll_to(at.1);
        f
    }

    // ---- scripts ----

    /// Scripts in the page that have not run yet, in the order they should run.
    pub fn new_scripts(&mut self) -> Vec<Script> {
        let d = self.doc();
        let all = d.query_selector_all("script").map(|v| v.to_vec()).unwrap_or_default();
        let a =
            |n: NodeId, k: &str| d.get_node(n).and_then(|n| n.attr(blitz_dom::LocalName::from(k)).map(str::to_string));
        let mut out = vec![];
        let mut seen = vec![];
        for n in all.into_iter().filter(|n| !self.scripts_seen.contains(n)) {
            seen.push(n);
            let kind = a(n, "type").unwrap_or_default().to_lowercase();
            let module = kind == "module";
            if !(module || kind.is_empty() || kind.contains("javascript")) || a(n, "nomodule").is_some() {
                continue;
            }
            let src = a(n, "src").and_then(|s| self.url.join(s.trim()).ok());
            let late = module || src.is_some() && a(n, "defer").is_some();
            let code =
                if src.is_some() { String::new() } else { d.get_node(n).map(|n| n.text_content()).unwrap_or_default() };
            out.push(Script { node: n, src, code, module, late });
        }
        drop(d);
        self.scripts_seen.extend(seen);
        out.sort_by_key(|s| s.late);
        out
    }

    pub fn has_scripts(&self) -> bool {
        self.doc().query_selector("script").is_ok_and(|s| s.is_some())
    }

    /// Runs the scripts of a freshly loaded page. `load` fetches a script by its address.
    /// `budget` is the longest time in milliseconds the scripts may use.
    pub fn start_scripts(
        &mut self,
        outside: Rc<dyn Outside>,
        load: &dyn Fn(&Url) -> Result<String, String>,
        budget: f64,
    ) {
        let first = self.new_scripts();
        if first.is_empty() && !self.has_handlers() {
            return;
        }
        self.layout();
        match Js::new(self.doc.clone(), self.url.clone(), self.js_view(), outside) {
            Ok(js) => self.js = Some(js),
            Err(e) => return self.note("error", format!("Scripts could not start: {e}")),
        }
        let end = clock::real() + budget;
        self.run_all(first, load, end);
        for s in ["interactive", "complete"] {
            if let Some(js) = &mut self.js {
                js.stage(s);
            }
            self.after_scripts();
        }
        let more = self.new_scripts();
        self.run_all(more, load, end);
        let t = std::time::Instant::now();
        self.settle(3000.0, end, load);
        if std::env::var_os("CAIUS_TRACE").is_some() {
            eprintln!("trace: settle (timers) {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
        }
    }

    /// For pages without a network, such as those in the preview.
    pub fn start_scripts_offline(&mut self, budget: f64) {
        self.start_scripts(Rc::new(NoOutside), &|u| Err(format!("{u} is not available here")), budget);
    }

    fn has_handlers(&self) -> bool {
        self.doc().query_selector("[onclick],[onload],[onchange],[oninput],[onsubmit]").is_ok_and(|s| s.is_some())
    }

    fn run_all(&mut self, list: Vec<Script>, load: &dyn Fn(&Url) -> Result<String, String>, end: f64) {
        for s in list {
            if clock::real() > end {
                self.note("warn", "The page used up its time for scripts. The rest did not run.".into());
                return;
            }
            let path = s.src.as_ref().unwrap_or(&self.url).to_string();
            let code = match &s.src {
                Some(u) => match load(u) {
                    Ok(c) => c,
                    Err(e) => {
                        self.note("load", e);
                        if let Some(js) = &mut self.js {
                            js.loaded(s.node, false);
                        }
                        continue;
                    }
                },
                None => s.code,
            };
            let t = std::time::Instant::now();
            let bytes = code.len();
            if let Some(js) = &mut self.js {
                js.run(s.node, &code, &path, s.module);
                if s.src.is_some() {
                    js.loaded(s.node, true);
                }
            }
            if std::env::var_os("CAIUS_TRACE").is_some() {
                eprintln!("trace: script {:.1} ms, {bytes} bytes, {path}", t.elapsed().as_secs_f64() * 1000.0);
            }
            self.after_scripts();
        }
    }

    /// Lets timers run until nothing is due for a while. Waiting is skipped, not done.
    pub fn settle(&mut self, ahead: f64, end: f64, load: &dyn Fn(&Url) -> Result<String, String>) {
        let stop = clock::now() + ahead;
        // Looking through the whole page for new scripts costs more than a timer does, so it is done every
        // 50 ms of page time, and once more at the end. A script added by a timer runs at most 50 ms late.
        let mut looked = f64::NEG_INFINITY;
        let trace = std::env::var_os("CAIUS_TRACE").is_some();
        let (mut ticks, mut t_tick, mut t_look) = (0u32, 0f64, 0f64);
        for _ in 0..600 {
            let Some(at) = self.js.as_mut().and_then(Js::next) else { break };
            if at > stop || clock::real() > end {
                break;
            }
            clock::skip_to(at);
            let t0 = std::time::Instant::now();
            if let Some(js) = &mut self.js {
                js.tick();
            }
            self.after_scripts();
            t_tick += t0.elapsed().as_secs_f64() * 1000.0;
            ticks += 1;
            if at - looked >= 50.0 {
                looked = at;
                let t1 = std::time::Instant::now();
                let more = self.new_scripts();
                if !more.is_empty() {
                    self.run_all(more, load, end);
                }
                t_look += t1.elapsed().as_secs_f64() * 1000.0;
            }
        }
        if trace {
            eprintln!("trace: timers {ticks} ticks, tick {t_tick:.1} ms, looking for scripts {t_look:.1} ms");
        }
        if clock::real() <= end {
            let more = self.new_scripts();
            if !more.is_empty() {
                self.run_all(more, load, end);
            }
        }
    }

    /// Runs timers that are due now. Call this from the loop of a window. Returns whether to draw again.
    pub fn tick(&mut self) -> bool {
        let due = self.js.as_mut().and_then(Js::next).is_some_and(|t| t <= clock::now());
        if due {
            if let Some(js) = &mut self.js {
                js.tick();
            }
            self.after_scripts();
        }
        due || self.doc().is_animating()
    }

    fn after_scripts(&mut self) {
        let Some(js) = &mut self.js else { return };
        let w = js.wishes();
        for (level, text) in w.log {
            if self.notes.len() < 300 {
                self.notes.push(Note { level, text });
            }
        }
        if let Some(u) = w.here.filter(|u| *u != self.url) {
            self.url = u;
        }
        if let Some(f) = w.submit.filter(|f| self.doc().get_node(*f).is_some()) {
            self.doc().submit_form(f, f);
        }
        if let Some(u) = w.go.and_then(|u| Url::parse(&u).ok()) {
            self.ways.set(Go { url: u, method: "GET".into(), mime: None, body: vec![] });
        }
    }

    fn note(&mut self, level: &str, text: String) {
        self.notes.push(Note { level: level.into(), text });
    }

    fn fire_window(&mut self, name: &str) {
        if let Some(js) = &mut self.js {
            js.fire(None, name, "Event", &json!({}));
        }
        self.after_scripts();
    }

    // ---- input ----

    fn send(&mut self, e: UiEvent) {
        let mut doc = self.doc.clone();
        match &mut self.js {
            Some(js) => {
                js.stale();
                EventDriver::new(&mut doc, ToScripts(js)).handle_ui_event(e);
                // Clicks made by scripts leave events behind.
                EventDriver::new(&mut doc, ToScripts(js)).flush_pending_events();
            }
            None => doc.handle_ui_event(e),
        }
        self.after_scripts();
    }

    pub fn scroll(&self) -> (f64, f64) {
        let s = self.doc().viewport_scroll();
        (s.x, s.y)
    }

    pub fn scroll_to(&mut self, y: f64) {
        let s = self.scroll();
        self.doc_mut().scroll_viewport_by(-s.0, y - s.1);
    }

    pub fn hover(&mut self, x: f32, y: f32) {
        let p = pointer(x, y, self.scroll(), false);
        self.send(UiEvent::PointerMove(p));
    }

    pub fn press(&mut self, x: f32, y: f32) {
        let p = pointer(x, y, self.scroll(), true);
        self.send(UiEvent::PointerDown(p));
    }

    pub fn release(&mut self, x: f32, y: f32) {
        let p = pointer(x, y, self.scroll(), false);
        self.send(UiEvent::PointerUp(p));
    }

    pub fn click(&mut self, x: f32, y: f32) {
        self.hover(x, y);
        self.press(x, y);
        self.release(x, y);
        self.layout();
    }

    /// Turns the wheel over a point: positive goes down. Boxes that scroll themselves come first.
    pub fn wheel(&mut self, x: f32, y: f32, dx: f64, dy: f64) {
        let p = pointer(x, y, self.scroll(), false);
        self.send(UiEvent::Wheel(BlitzWheelEvent {
            delta: BlitzWheelDelta::Pixels(-dx, -dy),
            phase: Default::default(),
            source: Default::default(),
            coords: p.coords,
            buttons: p.buttons,
            mods: p.mods,
            element: p.element,
        }));
    }

    /// Presses a key. `key` is a name such as `Enter`, or the character itself.
    pub fn key(&mut self, key: &str, mods: Modifiers) {
        let key = Key::from_str(key).unwrap_or_else(|_| Key::Character(key.into()));
        let text = match &key {
            Key::Character(c) if !mods.intersects(Modifiers::CONTROL | Modifiers::META) => Some(SmolStr::new(c)),
            _ => None,
        };
        for state in [KeyState::Pressed, KeyState::Released] {
            let e = BlitzKeyEvent {
                key: key.clone(),
                code: Code::Unidentified,
                modifiers: mods,
                location: Location::Standard,
                is_auto_repeating: false,
                is_composing: false,
                state,
                text: text.clone(),
            };
            self.send(if state == KeyState::Pressed { UiEvent::KeyDown(e) } else { UiEvent::KeyUp(e) });
        }
        self.layout();
    }

    /// Clicks an element in its middle, after scrolling it into view.
    pub fn click_node(&mut self, n: NodeId) -> bool {
        self.show(n);
        let Some([x, y, w, h]) = self.rect(n) else { return false };
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let hit = self.doc().element_from_point(cx, cy);
        let inside = |mut at: Option<NodeId>| {
            let d = self.doc();
            while let Some(a) = at {
                if a == n {
                    return true;
                }
                at = d.get_node(a).and_then(|a| a.parent);
            }
            false
        };
        if inside(hit) {
            self.click(cx, cy);
        } else {
            // Something covers it, or it wraps over lines: send the click to it directly.
            let e = click_event(n, cx, cy, self.scroll());
            self.dispatch(e);
        }
        true
    }

    fn dispatch(&mut self, e: DomEvent) {
        self.doc_mut().queue_event(e);
        let mut doc = self.doc.clone();
        match &mut self.js {
            Some(js) => EventDriver::new(&mut doc, ToScripts(js)).flush_pending_events(),
            None => {
                doc.poll(None);
            }
        }
        self.after_scripts();
        self.layout();
    }

    /// Puts text into a field the way a person would leave it: focused, changed, and announced.
    pub fn fill(&mut self, n: NodeId, text: &str) -> bool {
        if self.doc().get_node(n).and_then(|n| n.element_data()).is_none_or(|e| e.text_input_data().is_none()) {
            return false;
        }
        self.show(n);
        self.doc_mut().set_focus_to(n);
        set_value(&mut self.doc_mut(), n, text);
        if let Some(js) = &mut self.js {
            js.stale();
            for (e, kind) in [("input", "InputEvent"), ("change", "Event")] {
                js.fire(
                    Some(n),
                    e,
                    kind,
                    &json!({"bubbles": true, "isTrusted": true, "data": text, "inputType": "insertText"}),
                );
            }
        }
        self.after_scripts();
        self.layout();
        true
    }

    pub fn show(&mut self, n: NodeId) {
        let Some([_, y, _, h]) = self.rect(n) else { return };
        if y < 0.0 || y + h > self.view.height as f32 {
            self.doc_mut().scroll_into_view(
                n,
                ScrollBehavior::Instant,
                ScrollLogicalPosition::Center,
                ScrollLogicalPosition::Nearest,
            );
            self.layout();
        }
    }

    /// Place of an element in the view, in CSS pixels.
    pub fn rect(&self, n: NodeId) -> Option<[f32; 4]> {
        let r = self.doc().get_client_bounding_rect(n)?;
        Some([r.x as f32, r.y as f32, r.width as f32, r.height as f32])
    }

    pub fn find(&self, selector: &str) -> Option<NodeId> {
        self.doc().query_selector(selector).ok().flatten()
    }

    /// Text of a field, for tests and for reading a page.
    pub fn value(&self, n: NodeId) -> Option<String> {
        self.doc().get_node(n)?.element_data()?.text_input_data().map(|t| t.editor.text().to_string())
    }

    pub fn text_of(&self, n: NodeId) -> String {
        self.doc().get_node(n).map(|n| n.text_content()).unwrap_or_default()
    }
}

fn viewport(v: &View) -> Viewport {
    let px = |n: u32| (n as f32 * v.scale).round() as u32;
    Viewport::new(px(v.width), px(v.height), v.scale, if v.dark { ColorScheme::Dark } else { ColorScheme::Light })
}
