//! The few things a page needs from the web browser around it.
use js_sys::{Reflect, Uint8Array};
use wasm_bindgen::{Clamped, JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, HtmlElement, ImageData, RequestInit, Response};

pub fn window() -> web_sys::Window {
    web_sys::window().unwrap_or_else(|| unreachable!("this runs in a page"))
}

pub fn now() -> f64 {
    window().performance().map_or(0.0, |p| p.now())
}

pub fn element(id: &str) -> Option<HtmlElement> {
    window().document()?.get_element_by_id(id)?.dyn_into().ok()
}

pub fn prefers_dark() -> bool {
    window().match_media("(prefers-color-scheme: dark)").ok().flatten().is_some_and(|m| m.matches())
}

pub fn theme(dark: bool) {
    if let Some(r) = window().document().and_then(|d| d.document_element()) {
        let _ = r.set_attribute("data-theme", if dark { "dark" } else { "light" });
    }
}

fn location(key: &str) -> Option<String> {
    let l = Reflect::get(&window(), &"location".into()).ok()?;
    Reflect::get(&l, &key.into()).ok()?.as_string()
}

pub fn hash() -> String {
    location("hash").unwrap_or_default().trim_start_matches('#').to_string()
}

pub fn set_hash(h: &str) {
    if let Ok(l) = Reflect::get(&window(), &"location".into()) {
        let _ = Reflect::set(&l, &"hash".into(), &h.into());
    }
}

pub fn copy(text: &str) {
    let _ = window().navigator().clipboard().write_text(text);
}

pub struct Got {
    pub status: u16,
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// Loads an address the way any script in a page can: only from servers that allow it.
pub async fn fetch(url: &str, accept: &str) -> Result<Got, String> {
    let init = RequestInit::new();
    init.set_method("GET");
    if !accept.is_empty() {
        let h = web_sys::Headers::new().map_err(|_| "headers")?;
        h.append("accept", accept).map_err(|_| "headers")?;
        init.set_headers(&h);
    }
    let fail = |_: JsValue| "blocked".to_string();
    let r: Response =
        JsFuture::from(window().fetch_with_str_and_init(url, &init)).await.map_err(fail)?.dyn_into().map_err(fail)?;
    let mime = r.headers().get("content-type").ok().flatten().unwrap_or_default();
    let status = r.status();
    let b = JsFuture::from(r.array_buffer().map_err(fail)?).await.map_err(fail)?;
    Ok(Got { status, mime, bytes: Uint8Array::new(&b).to_vec() })
}

pub fn draw(c: &HtmlCanvasElement, f: &caius_browse::Frame) {
    if (c.width(), c.height()) != (f.width, f.height) {
        c.set_width(f.width);
        c.set_height(f.height);
    }
    let ctx = c.get_context("2d").ok().flatten().and_then(|x| x.dyn_into::<CanvasRenderingContext2d>().ok());
    if let (Some(ctx), Ok(img)) =
        (ctx, ImageData::new_with_u8_clamped_array_and_sh(Clamped(&f.pixels), f.width, f.height))
    {
        let _ = ctx.put_image_data(&img, 0.0, 0.0);
    }
}

pub fn picture(png: &[u8]) -> String {
    let mut s = String::new();
    png.iter().for_each(|b| s.push(*b as char));
    format!("data:image/png;base64,{}", window().btoa(&s).unwrap_or_default())
}

pub fn scale() -> f32 {
    (window().device_pixel_ratio() as f32).clamp(1.0, 2.0)
}
