//! What a page waits for. The engine only writes down requests; whoever owns the page loads them:
//! threads on the desktop, `fetch` in a web page.

use blitz_traits::navigation::{NavigationOptions, NavigationProvider};
use blitz_traits::net::{Body, Bytes, NetHandler, NetProvider, Request};
use std::sync::{Mutex, MutexGuard};
use url::Url;

/// One file a page needs.
pub struct Wanted {
    pub url: Url,
    handler: Box<dyn NetHandler>,
}

impl Wanted {
    pub fn done(self, bytes: Vec<u8>) {
        self.handler.bytes(self.url.to_string(), Bytes::from(bytes));
    }
    pub fn fail(self, why: &str) {
        self.handler.error(self.url.to_string(), why.to_string());
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
pub struct Queue(Mutex<Vec<Wanted>>);

impl Queue {
    pub fn take(&self) -> Vec<Wanted> {
        std::mem::take(&mut lock(&self.0))
    }
    pub fn is_empty(&self) -> bool {
        lock(&self.0).is_empty()
    }
}

impl NetProvider for Queue {
    fn fetch(&self, _doc: usize, request: Request, handler: Box<dyn NetHandler>) {
        let w = Wanted { url: request.url, handler };
        if w.url.scheme() == "data" {
            match data_url(w.url.as_str()) {
                Some(b) => w.done(b),
                None => w.fail("broken data address"),
            }
        } else {
            lock(&self.0).push(w);
        }
    }
}

/// The contents of a `data:` address.
pub fn data_url(url: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let (head, body) = url.strip_prefix("data:")?.split_once(',')?;
    let mut out = Vec::with_capacity(body.len());
    let b = body.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let hex = |c: Option<&u8>| c.and_then(|c| (*c as char).to_digit(16));
        match (b[i], hex(b.get(i + 1)), hex(b.get(i + 2))) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    if head.trim_end().to_lowercase().ends_with(";base64") {
        out.retain(|c| !c.is_ascii_whitespace());
        while out.last() == Some(&b'=') {
            out.pop();
        }
        return base64::engine::general_purpose::STANDARD_NO_PAD.decode(out).ok();
    }
    Some(out)
}

/// Where a click or a form wants to go.
#[derive(Debug, Clone, PartialEq)]
pub struct Go {
    pub url: Url,
    pub method: String,
    pub mime: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Default)]
pub struct Ways(Mutex<Option<Go>>);

impl Ways {
    pub fn take(&self) -> Option<Go> {
        lock(&self.0).take()
    }
    pub fn set(&self, go: Go) {
        *lock(&self.0) = Some(go);
    }
}

impl NavigationProvider for Ways {
    fn navigate_to(&self, o: NavigationOptions) {
        let mut mime = o.content_type.clone();
        let body = match o.document_resource {
            Body::Bytes(b) => b.to_vec(),
            Body::Form(f) => {
                let mut s = url::form_urlencoded::Serializer::new(String::new());
                f.0.iter().for_each(|e| {
                    s.append_pair(&e.name, e.value.as_ref());
                });
                mime = Some("application/x-www-form-urlencoded".into());
                s.finish().into_bytes()
            }
            Body::Empty => vec![],
        };
        self.set(Go { url: o.url, method: o.method.to_string(), mime, body });
    }
}
