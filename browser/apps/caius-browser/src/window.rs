//! The window. The bar at the top is a small page drawn by the same engine as everything else.
//!
//! Mark: press the button or Ctrl+M, then click a thing or draw a box, type the question and press
//! Enter. The mark goes to standard output as one line of JSON and to `.caius/marks/`, where Caius
//! picks it up.

use caius_browse::mark::{Mark, Rect};
use caius_browse::policy::{Policy, Who};
use caius_browse::tools::Browser;
use caius_browse::{Modifiers, Page, View};
use serde_json::json;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{CursorIcon, Window, WindowId};

/// Height of the bar in CSS pixels.
const BAR: u32 = 52;
const ACCENT: [u8; 3] = [77, 103, 251];

type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

struct App {
    browser: Browser,
    bar: Page,
    start: Option<String>,
    folder: PathBuf,
    win: Option<(Rc<Window>, Surface)>,
    mouse: (f32, f32),
    mods: winit::keyboard::ModifiersState,
    marking: bool,
    /// Where the button went down while marking.
    from: Option<(f32, f32)>,
    under: Option<(Rect, String)>,
    /// A finished mark waits for its question.
    asking: Option<Mark>,
    in_bar: bool,
    shown: (String, bool, bool, String),
    status: String,
    dirty: bool,
}

pub fn open(policy: Policy, view: View, start: Option<String>, folder: PathBuf) -> Result<(), String> {
    let e = EventLoop::new().map_err(|e| format!("No window system: {e}. Try `caius-browser shot` or `mcp`."))?;
    let bar = Page::new("", caius_browse::blank(), View { height: BAR, ..view.clone() });
    let mut app = App {
        browser: Browser::new(policy, view),
        bar,
        start,
        folder,
        win: None,
        mouse: (0.0, 0.0),
        mods: Default::default(),
        marking: false,
        from: None,
        under: None,
        asking: None,
        in_bar: false,
        shown: Default::default(),
        status: String::new(),
        dirty: true,
    };
    e.run_app(&mut app).map_err(|e| e.to_string())
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;").replace('\'', "&#39;")
}

fn bar_html(url: &str, marking: bool, asking: bool, status: &str, dark: bool) -> String {
    let (bg, ink, soft, field, line) = if dark {
        ("#161617", "#ececee", "#a4a4ab", "#232324", "#333335")
    } else {
        ("#f6f6f7", "#15161c", "#63646f", "#ffffff", "#e3e3e8")
    };
    let (on, on_ink) = if marking || asking { ("#4d67fb", "#ffffff") } else { (field, ink) };
    let main = if asking {
        format!(
            "<form id=ask><input id=q placeholder='Ask about the marked part, then press Enter' autocomplete=off></form><span class=s>{}</span>",
            escape(status)
        )
    } else {
        format!(
            "<form id=go><input id=u value=\"{}\" placeholder='Search or type an address'></form>{}",
            escape(url),
            if status.is_empty() { String::new() } else { format!("<span class=s>{}</span>", escape(status)) }
        )
    };
    format!(
        "<style>*{{box-sizing:border-box}}body{{margin:0;height:{BAR}px;display:flex;align-items:center;gap:6px;padding:0 10px;background:{bg};color:{ink};border-bottom:1px solid {line};font:14px system-ui,sans-serif}}form{{flex:1;margin:0;display:flex}}input{{flex:1;height:34px;border:1px solid {line};border-radius:9px;background:{field};color:{ink};padding:0 12px;font:14px system-ui,sans-serif}}button{{height:34px;min-width:34px;border:1px solid transparent;border-radius:9px;background:transparent;color:{ink};font:15px system-ui,sans-serif;padding:0 9px}}button:hover{{background:{line}}}#mark{{border-color:{line};background:{on};color:{on_ink};padding:0 14px;font-size:14px}}.s{{color:{soft};font-size:12.5px;max-width:320px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}</style><button id=back aria-label=Back>&#8592;</button><button id=next aria-label=Forward>&#8594;</button><button id=again aria-label=Reload>&#8635;</button>{main}<button id=mark>{}</button>",
        if asking {
            "Cancel"
        } else if marking {
            "Marking"
        } else {
            "Mark"
        }
    )
}

impl App {
    fn redraw(&mut self) {
        self.dirty = true;
        if let Some((w, _)) = &self.win {
            w.request_redraw();
        }
    }

    fn refresh_bar(&mut self) {
        let url = if self.browser.page.url.as_str() == "about:blank" {
            String::new()
        } else {
            self.browser.page.url.to_string()
        };
        let now = (url.clone(), self.marking, self.asking.is_some(), self.status.clone());
        if now == self.shown {
            return;
        }
        let v = View { height: BAR, ..self.browser.page.view().clone() };
        self.bar = Page::new(
            &bar_html(&url, self.marking, self.asking.is_some(), &self.status, v.dark),
            caius_browse::blank(),
            v,
        );
        self.bar.layout();
        if self.asking.is_some()
            && let Some(q) = self.bar.find("#q")
        {
            self.bar.click_node(q);
            self.in_bar = true;
        }
        self.shown = now;
        if let Some((w, _)) = &self.win {
            let t = self.browser.page.title();
            w.set_title(if t.is_empty() { "Caius Browser" } else { &t });
        }
    }

    fn go(&mut self, to: &str) {
        self.status = "Loading".into();
        let r = self.browser.open(to, Who::Person);
        self.done(r.map(|()| true));
    }

    fn done(&mut self, r: Result<bool, caius_browse::net::LoadError>) {
        self.status.clear();
        match r {
            Ok(_) => {
                let refused = self.browser.net.take_refused().len();
                if refused > 0 {
                    self.status = format!("{refused} requests blocked");
                }
            }
            Err(e) => {
                let v = self.browser.page.view().clone();
                self.browser.page =
                    Page::message("This page did not open", &e.to_string(), self.browser.page.url.clone(), v);
            }
        }
        (self.under, self.asking, self.from) = (None, None, None);
        self.redraw();
    }

    fn mark_mode(&mut self, on: bool) {
        (self.marking, self.asking, self.under, self.from) = (on, None, None, None);
        self.status = if on { "Click a thing or draw a box".into() } else { String::new() };
        if let Some((w, _)) = &self.win {
            w.set_cursor(if on { CursorIcon::Crosshair } else { CursorIcon::Default });
        }
        self.redraw();
    }

    fn click_bar(&mut self) {
        self.bar.click(self.mouse.0, self.mouse.1);
        let id = self
            .bar
            .element_at(self.mouse.0, self.mouse.1, 0)
            .map(|e| self.bar.mark_node(e.0).map(|m| m.selector).unwrap_or_default())
            .unwrap_or_default();
        self.in_bar = matches!(id.as_str(), "#u" | "#q");
        match id.as_str() {
            "#back" => {
                let r = self.browser.back(-1);
                self.done(r);
            }
            "#next" => {
                let r = self.browser.back(1);
                self.done(r);
            }
            "#again" => {
                let r = self.browser.reload().map(|()| true);
                self.done(r);
            }
            "#mark" => self.mark_mode(!self.marking && self.asking.is_none()),
            _ => self.redraw(),
        }
    }

    fn finish_mark(&mut self, x: f32, y: f32) {
        let Some((fx, fy)) = self.from.take() else { return };
        let (w, h) = ((x - fx).abs(), (y - fy).abs());
        let m = if w > 6.0 && h > 6.0 {
            self.browser.page.mark_area([fx.min(x), fy.min(y), w, h])
        } else {
            self.browser.page.mark_at(x, y, 0)
        };
        if let Some(m) = m {
            self.under = Some((m.rect, m.label.clone()));
            self.status = m.label.clone();
            self.asking = Some(m);
            self.marking = false;
        }
        self.redraw();
    }

    /// Hands the question on: one line of JSON for the program that started us, and two files.
    fn ask(&mut self, question: &str) {
        let Some(m) = self.asking.take() else { return };
        let label = m.label.clone();
        let selector = m.selector.clone();
        let text = self.browser.keep_mark(m, question);
        let png = self.browser.marks.last().map(|m| m.2.clone()).unwrap_or_default();
        let dir = self.folder.join(".caius/marks");
        let name = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let saved = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(dir.join(format!("{name}.png")), png))
            .and_then(|()| std::fs::write(dir.join(format!("{name}.md")), &text));
        println!(
            "{}",
            json!({"event": "mark", "question": question, "label": label, "selector": selector, "url": self.browser.page.url.as_str(), "message": text, "picture": saved.is_ok().then(|| dir.join(format!("{name}.png")))})
        );
        self.mark_mode(false);
        self.status = if saved.is_ok() { "Sent to Caius".into() } else { "Could not save the mark".into() };
        self.in_bar = false;
        self.redraw();
    }

    fn key(&mut self, key: &Key) {
        let ctrl = self.mods.control_key() || self.mods.super_key();
        let name = match key {
            Key::Named(n) => match n {
                NamedKey::Space => " ".to_string(),
                n => format!("{n:?}"),
            },
            Key::Character(c) => c.to_string(),
            _ => return,
        };
        match (ctrl, name.as_str()) {
            (true, "m") => return self.mark_mode(!self.marking),
            (true, "l") => {
                if let Some(u) = self.bar.find("#u") {
                    self.bar.click_node(u);
                    self.in_bar = true;
                }
                return self.redraw();
            }
            (true, "r") => {
                let r = self.browser.reload().map(|()| true);
                return self.done(r);
            }
            (false, "Escape") => return self.mark_mode(false),
            _ => {}
        }
        let mut m = Modifiers::empty();
        m.set(Modifiers::CONTROL, self.mods.control_key());
        m.set(Modifiers::SHIFT, self.mods.shift_key());
        m.set(Modifiers::ALT, self.mods.alt_key());
        m.set(Modifiers::META, self.mods.super_key());
        if self.in_bar {
            if name == "Enter" {
                let get = |p: &Page, s: &str| p.find(s).and_then(|n| p.value(n)).unwrap_or_default();
                if self.asking.is_some() {
                    let q = get(&self.bar, "#q");
                    return self.ask(if q.trim().is_empty() { "What is this?" } else { &q });
                }
                let u = get(&self.bar, "#u");
                self.in_bar = false;
                return self.go(&u);
            }
            self.bar.key(&name, m);
        } else {
            let page = f64::from(self.browser.page.view().height);
            let step = match name.as_str() {
                "ArrowDown" => 60.0,
                "ArrowUp" => -60.0,
                "PageDown" => page * 0.9,
                "PageUp" => -page * 0.9,
                "End" => 1e7,
                "Home" => -1e7,
                _ => 0.0,
            };
            self.browser.page.key(&name, m);
            if step != 0.0 {
                let y = self.browser.page.scroll().1;
                self.browser.page.scroll_to((y + step).max(0.0));
            }
            let r = self.browser.follow(Who::Person);
            if !matches!(r, Ok(false)) {
                self.done(r);
            }
        }
        self.redraw();
    }

    fn paint(&mut self) {
        self.refresh_bar();
        let Some((win, surface)) = &mut self.win else { return };
        let size = win.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        if surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buf) = surface.buffer_mut() else { return };
        let bar = self.bar.frame();
        let body = self.browser.page.frame();
        let top = bar.height;
        let wide = size.width as usize;
        buf.fill(0x00ff_ffff);
        for (f, at) in [(&bar, 0), (&body, top)] {
            for y in 0..f.height.min(size.height.saturating_sub(at)) {
                let row = &f.pixels[(y * f.width * 4) as usize..][..(f.width.min(size.width) * 4) as usize];
                let to = &mut buf[(y + at) as usize * wide..];
                for (p, t) in row.as_chunks::<4>().0.iter().zip(to) {
                    *t = u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2]);
                }
            }
        }
        let s = self.browser.page.view().scale;
        let drawn = self
            .from
            .map(|(x, y)| {
                [
                    x.min(self.mouse.0),
                    y.min(self.mouse.1 - BAR as f32),
                    (self.mouse.0 - x).abs(),
                    (self.mouse.1 - BAR as f32 - y).abs(),
                ]
            })
            .filter(|r| r[2] > 6.0 && r[3] > 6.0);
        if let Some(r) = drawn.or(self.under.as_ref().map(|u| u.0)) {
            let [x0, y0, x1, y1] = [r[0] * s, r[1] * s, (r[0] + r[2]) * s, (r[1] + r[3]) * s].map(|v| v.round() as i64);
            for y in y0.max(0)..y1.min(i64::from(body.height)) {
                for x in x0.max(0)..x1.min(wide as i64) {
                    let edge = x < x0 + 2 || x >= x1 - 2 || y < y0 + 2 || y >= y1 - 2;
                    let Some(t) = buf.get_mut((y as usize + top as usize) * wide + x as usize) else { continue };
                    let mix = |old: u32, new: u8| if edge { u32::from(new) } else { (old * 7 + u32::from(new)) / 8 };
                    *t = mix(*t >> 16 & 255, ACCENT[0]) << 16
                        | mix(*t >> 8 & 255, ACCENT[1]) << 8
                        | mix(*t & 255, ACCENT[2]);
                }
            }
        }
        let _ = buf.present();
        self.dirty = false;
    }

    fn fit(&mut self) {
        let Some((w, _)) = &self.win else { return };
        let (s, size) = (w.scale_factor() as f32, w.inner_size());
        let (cw, ch) = ((size.width as f32 / s) as u32, (size.height as f32 / s) as u32);
        self.browser.page.resize(cw, ch.saturating_sub(BAR).max(1), s);
        self.bar.resize(cw, BAR, s);
        self.shown.0 = "\0".into();
        self.redraw();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, e: &ActiveEventLoop) {
        if self.win.is_some() {
            return;
        }
        let v = self.browser.page.view().clone();
        let made = e
            .create_window(
                Window::default_attributes()
                    .with_title("Caius Browser")
                    .with_inner_size(LogicalSize::new(v.width, v.height)),
            )
            .map(Rc::new);
        let surface = made.as_ref().ok().and_then(|w| {
            softbuffer::Context::new(w.clone()).ok().and_then(|c| softbuffer::Surface::new(&c, w.clone()).ok())
        });
        let (Ok(w), Some(s)) = (made, surface) else {
            eprintln!("The window could not be opened.");
            return e.exit();
        };
        self.win = Some((w, s));
        self.fit();
        if let Some(u) = self.start.take() {
            self.go(&u);
        }
    }

    fn window_event(&mut self, e: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => e.exit(),
            WindowEvent::RedrawRequested => self.paint(),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => self.fit(),
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.key(&event.logical_key)
            }
            WindowEvent::CursorMoved { position, .. } => {
                let s = self.browser.page.view().scale;
                self.mouse = (position.x as f32 / s, position.y as f32 / s);
                let y = self.mouse.1 - BAR as f32;
                if self.marking {
                    self.under = if y >= 0.0 {
                        self.browser.page.element_at(self.mouse.0, y, 0).map(|(_, r, l)| (r, l))
                    } else {
                        None
                    };
                    self.redraw();
                } else if y >= 0.0 {
                    self.browser.page.hover(self.mouse.0, y);
                    self.redraw();
                } else {
                    self.bar.hover(self.mouse.0, self.mouse.1);
                    self.redraw();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (f64::from(x) * 60.0, f64::from(y) * 60.0),
                    MouseScrollDelta::PixelDelta(p) => (p.x, p.y),
                };
                self.browser.page.wheel(self.mouse.0, self.mouse.1 - BAR as f32, -dx, -dy);
                self.browser.pump();
                self.redraw();
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                let (x, y) = (self.mouse.0, self.mouse.1 - BAR as f32);
                let down = state == ElementState::Pressed;
                if y < 0.0 {
                    if down {
                        self.click_bar();
                    }
                } else if self.marking {
                    if down {
                        self.from = Some((x, y));
                    } else {
                        self.finish_mark(x, y);
                    }
                } else if down {
                    self.in_bar = false;
                    self.browser.page.press(x, y);
                    self.redraw();
                } else {
                    self.browser.page.release(x, y);
                    let r = self.browser.follow(Who::Person);
                    if !matches!(r, Ok(false)) {
                        self.done(r);
                    }
                    self.redraw();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, e: &ActiveEventLoop) {
        if self.browser.page.tick() {
            self.redraw();
        }
        e.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(if self.dirty { 8 } else { 33 }),
        ));
    }
}
