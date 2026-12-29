//! Loading over HTTP on the desktop. Each hop is checked by the policy, and the address a name
//! resolves to is checked again, so a public name cannot point into the private network.

use crate::policy::{Policy, Verdict, Who, private_host, private_ip};
use crate::queue::Wanted;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use url::Url;

#[derive(Debug, Clone)]
pub struct Loaded {
    pub url: Url,
    pub status: u16,
    pub mime: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct Send {
    pub method: String,
    pub url: Url,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Send {
    pub fn get(url: Url) -> Self {
        Self { method: "GET".into(), url, headers: vec![], body: vec![] }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum LoadError {
    Ask(String),
    Refused(String),
    Failed(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Ask(s) => write!(f, "Permission needed: {s}"),
            LoadError::Refused(s) | LoadError::Failed(s) => f.write_str(s),
        }
    }
}

/// Refuses names that look public and resolve to a private address (DNS rebinding).
#[derive(Debug)]
struct Checked(DefaultResolver);

impl Resolver for Checked {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        let public = Url::parse(&uri.to_string()).is_ok_and(|u| !private_host(&u));
        if public && found.iter().any(|a| private_ip(a.ip())) {
            return Err(ureq::Error::Io(std::io::Error::other("this name points into your own network")));
        }
        Ok(found)
    }
}

struct Cookie {
    value: String,
    /// Scripts must not see it.
    hidden: bool,
    secure: bool,
}

struct Inner {
    agent: ureq::Agent,
    policy: Mutex<Policy>,
    /// Host to cookies. Kept in memory only, and never sent to a third party.
    jar: Mutex<HashMap<String, BTreeMap<String, Cookie>>>,
    cache: Mutex<HashMap<Url, Loaded>>,
    refused: Mutex<Vec<String>>,
    loaded: AtomicUsize,
}

/// One browsing profile. Clones share cookies and connections.
#[derive(Clone)]
pub struct Net(Arc<Inner>);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

const AGENT: &str = concat!("Mozilla/5.0 (compatible; CaiusBrowser/", env!("CARGO_PKG_VERSION"), ")");
const CACHE_BYTES: usize = 16 * 1024 * 1024;
/// The most pixels of a picture the browser will decode. A decoded picture takes 4 bytes a pixel,
/// so this is about 16 MB. Larger pictures are refused before they are decoded.
pub const MAX_IMAGE_PIXELS: u64 = 4_194_304;

/// Width and height from the header of a PNG, GIF, JPEG or WebP picture, without decoding it.
/// `None` when the format is not recognised; such pictures are not refused.
pub fn image_size(b: &[u8]) -> Option<(u64, u64)> {
    if b.len() >= 24 && b.starts_with(b"\x89PNG\r\n\x1a\n") {
        let w = u32::from_be_bytes(b[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(b[20..24].try_into().ok()?);
        return Some((w as u64, h as u64));
    }
    if b.len() >= 10 && (b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a")) {
        return Some((u16::from_le_bytes([b[6], b[7]]) as u64, u16::from_le_bytes([b[8], b[9]]) as u64));
    }
    if b.starts_with(&[0xFF, 0xD8]) {
        let mut i = 2;
        while i + 9 < b.len() {
            if b[i] != 0xFF {
                i += 1;
                continue;
            }
            let m = b[i + 1];
            if m == 0xFF {
                i += 1;
                continue;
            }
            // Start-of-frame markers, without DHT (C4), JPG (C8) and DAC (CC).
            if (0xC0..=0xCF).contains(&m) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
                let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u64;
                let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u64;
                return Some((w, h));
            }
            if matches!(m, 0xD8 | 0x01 | 0xD0..=0xD7) {
                i += 2;
                continue;
            }
            i += 2 + u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        }
        return None;
    }
    if b.len() >= 30 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        return match &b[12..16] {
            b"VP8 " => Some((
                (u16::from_le_bytes([b[26], b[27]]) & 0x3fff) as u64,
                (u16::from_le_bytes([b[28], b[29]]) & 0x3fff) as u64,
            )),
            b"VP8L" => {
                let v = u32::from_le_bytes([b[21], b[22], b[23], b[24]]) as u64;
                Some(((v & 0x3fff) + 1, ((v >> 14) & 0x3fff) + 1))
            }
            b"VP8X" => Some((
                1 + (b[24] as u64 | (b[25] as u64) << 8 | (b[26] as u64) << 16),
                1 + (b[27] as u64 | (b[28] as u64) << 8 | (b[29] as u64) << 16),
            )),
            _ => None,
        };
    }
    None
}

#[cfg(test)]
mod picture_size {
    use super::*;

    #[test]
    fn reads_the_size_of_each_format_from_its_header() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&3000u32.to_be_bytes());
        png.extend_from_slice(&2000u32.to_be_bytes());
        assert_eq!(image_size(&png), Some((3000, 2000)));

        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&[0x40, 0x0B, 0xB8, 0x0B]);
        assert_eq!(image_size(&gif), Some((2880, 3000)));

        // SOI, an APP0 segment of 16 bytes, then SOF0 with height 1200 and width 1600.
        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        jpg.extend_from_slice(&[0; 14]);
        jpg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08, 0x04, 0xB0, 0x06, 0x40]);
        jpg.extend_from_slice(&[0; 9]);
        assert_eq!(image_size(&jpg), Some((1600, 1200)));

        let mut webp = b"RIFF\0\0\0\0WEBPVP8 ".to_vec();
        webp.extend_from_slice(&[0; 10]);
        webp.extend_from_slice(&[0x10, 0x0E, 0x20, 0x0E]);
        webp.extend_from_slice(&[0; 4]);
        assert_eq!(image_size(&webp), Some((3600, 3616)));

        assert_eq!(image_size(b"not a picture at all, just text"), None);
    }
}

impl Net {
    pub fn new(policy: Policy) -> Self {
        // ring has no post-quantum key exchange yet, which is why rustls prefers aws-lc. In return this
        // builds everywhere with a C compiler alone. To switch: feature `rustls` of ureq, and drop this.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let t = Some(Duration::from_secs(policy.timeout_secs));
        let config = Config::builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .max_idle_connections_per_host(8)
            .timeout_global(t)
            .timeout_connect(Some(Duration::from_secs(8)))
            .user_agent(AGENT)
            .build();
        let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), Checked(DefaultResolver::default()));
        Net(Arc::new(Inner {
            agent,
            policy: Mutex::new(policy),
            jar: Mutex::default(),
            cache: Mutex::default(),
            refused: Mutex::default(),
            loaded: AtomicUsize::new(0),
        }))
    }

    pub fn policy(&self) -> MutexGuard<'_, Policy> {
        lock(&self.0.policy)
    }

    /// Requests that were refused since the last call, for the shield in the interface.
    pub fn take_refused(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.0.refused))
    }

    /// Opens a page.
    pub fn page(&self, send: &Send, who: Who) -> Result<Loaded, LoadError> {
        self.0.loaded.store(0, Ordering::Relaxed);
        self.follow(send, |u| self.policy().page(u, who), true)
    }

    /// Loads something the page asked for.
    pub fn part(&self, page: &Url, send: &Send) -> Result<Loaded, LoadError> {
        let n = self.0.loaded.fetch_add(1, Ordering::Relaxed);
        if n >= self.policy().max_files {
            return Err(LoadError::Refused("The page loads too many files.".into()));
        }
        let own = page.host_str() == send.url.host_str();
        self.follow(send, |u| self.policy().part(page, u), own)
    }

    fn follow(&self, send: &Send, check: impl Fn(&Url) -> Verdict, own: bool) -> Result<Loaded, LoadError> {
        let mut now = send.clone();
        for _ in 0..10 {
            let url = match check(&now.url) {
                Verdict::Go(u) => u,
                Verdict::Ask(s) => return Err(LoadError::Ask(s)),
                Verdict::No(s) => {
                    lock(&self.0.refused).push(s.clone());
                    return Err(LoadError::Refused(s));
                }
            };
            now.url = url.clone();
            if url.scheme() == "file" {
                return self.file(&url);
            }
            let plain = now.method == "GET" && now.headers.is_empty() && !private_host(&url);
            if plain
                && !own
                && let Some(hit) = lock(&self.0.cache).get(&url)
            {
                return Ok(hit.clone());
            }
            let mut rq = ureq::http::Request::builder().method(now.method.as_str()).uri(url.as_str());
            rq = rq.header("accept-language", "en-US,en;q=0.8");
            if !now.headers.iter().any(|h| h.0.eq_ignore_ascii_case("accept")) {
                rq =
                    rq.header("accept", "text/html,application/xhtml+xml,image/webp,image/png,image/svg+xml,*/*;q=0.8");
            }
            for (k, v) in &now.headers {
                // The page may not pretend to be another site or read our cookies.
                if !["cookie", "host", "origin", "referer", "content-length", "connection"]
                    .contains(&k.to_lowercase().as_str())
                {
                    rq = rq.header(k.as_str(), v.as_str());
                }
            }
            if own && let Some(c) = self.cookies(&url, true) {
                rq = rq.header("cookie", c);
            }
            let failed = |e: ureq::Error| {
                LoadError::Failed(format!("{} could not be loaded: {e}", url.host_str().unwrap_or("The page")))
            };
            let rq = rq.body(now.body.clone()).map_err(|e| LoadError::Failed(e.to_string()))?;
            let mut res = self.0.agent.run(rq).map_err(failed)?;
            let head = |n: &str| res.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            if own {
                for c in res.headers().get_all("set-cookie").iter().filter_map(|v| v.to_str().ok()) {
                    self.keep(&url, c, false);
                }
            }
            let status = res.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308)
                && let Ok(next) = url.join(&head("location"))
            {
                if matches!(status, 301..=303) {
                    now.method = "GET".into();
                    now.body.clear();
                    now.headers.retain(|h| !h.0.eq_ignore_ascii_case("content-type"));
                }
                if next.host_str() != url.host_str() {
                    now.headers.retain(|h| !h.0.eq_ignore_ascii_case("authorization"));
                }
                now.url = next;
                continue;
            }
            let (mime, keep) = (head("content-type"), !head("cache-control").contains("no-store"));
            let max = self.policy().max_bytes;
            let mut bytes = vec![];
            res.body_mut()
                .as_reader()
                .take(max + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| LoadError::Failed(e.to_string()))?;
            if bytes.len() as u64 > max {
                return Err(LoadError::Refused(format!("{url} is larger than {} MB.", max / 1_048_576)));
            }
            if mime.to_lowercase().starts_with("image/")
                && !mime.to_lowercase().contains("svg")
                && let Some((w, h)) = image_size(&bytes)
                && w.saturating_mul(h) > MAX_IMAGE_PIXELS
            {
                return Err(LoadError::Refused(format!(
                    "{url} is {w} by {h} pixels. This browser decodes pictures up to {} megapixels.",
                    MAX_IMAGE_PIXELS / 1_000_000
                )));
            }
            let got = Loaded { url: url.clone(), status, mime, bytes };
            if plain && !own && keep && status == 200 {
                let mut c = lock(&self.0.cache);
                if c.values().map(|l| l.bytes.len()).sum::<usize>() + got.bytes.len() > CACHE_BYTES {
                    c.clear();
                }
                c.insert(url, got.clone());
            }
            return Ok(got);
        }
        Err(LoadError::Failed("The page redirects in a circle.".into()))
    }

    fn file(&self, url: &Url) -> Result<Loaded, LoadError> {
        let path = url.to_file_path().map_err(|()| LoadError::Failed("This is not a file on this computer.".into()))?;
        let path = if path.is_dir() { path.join("index.html") } else { path };
        let bytes = std::fs::read(&path).map_err(|e| LoadError::Failed(format!("{}: {e}", path.display())))?;
        let mime = match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
            "html" | "htm" => "text/html",
            "css" => "text/css",
            "js" | "mjs" => "text/javascript",
            "json" => "application/json",
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "txt" | "md" => "text/plain",
            _ => "",
        };
        Ok(Loaded { url: url.clone(), status: 200, mime: mime.into(), bytes })
    }

    /// Loads everything a page waits for, several files at once.
    pub fn deliver(&self, page: &Url, wanted: Vec<Wanted>) -> Vec<String> {
        // Six connections to one host at most, as Chrome does, and 24 in all. More than that makes a server's
        // queue of waiting connections overflow, and the client then waits a second for each retry.
        let hosts: std::collections::HashSet<String> =
            wanted.iter().filter_map(|w| w.url.host_str().map(str::to_string)).collect();
        let threads = (6 * hosts.len().max(1)).min(24);
        let jobs: Vec<Mutex<Option<Wanted>>> = wanted.into_iter().map(|w| Mutex::new(Some(w))).collect();
        let next = AtomicUsize::new(0);
        let failed = Mutex::new(vec![]);
        std::thread::scope(|s| {
            for _ in 0..jobs.len().min(threads) {
                s.spawn(|| {
                    while let Some(w) = jobs.get(next.fetch_add(1, Ordering::Relaxed)).and_then(|j| lock(j).take()) {
                        let t0 = std::time::Instant::now();
                        let fetched = self.part(page, &Send::get(w.url.clone()));
                        let fetch_ms = t0.elapsed().as_secs_f64() * 1000.0;
                        if std::env::var_os("CAIUS_TRACE").is_some() {
                            let size = fetched.as_ref().map(|l| l.bytes.len()).unwrap_or(0);
                            eprintln!("trace: fetch {fetch_ms:.1} ms, {size} bytes, {}", w.url);
                        }
                        match fetched {
                            Ok(l) if l.status < 400 => {
                                let t1 = std::time::Instant::now();
                                let shown = w.url.to_string();
                                w.done(l.bytes);
                                if std::env::var_os("CAIUS_TRACE").is_some() {
                                    eprintln!(
                                        "trace: handed over {:.1} ms, {shown}",
                                        t1.elapsed().as_secs_f64() * 1000.0
                                    );
                                }
                            }
                            Ok(l) => {
                                lock(&failed).push(format!("{} answered {}", w.url, l.status));
                                w.fail(&format!("status {}", l.status));
                            }
                            Err(e) => {
                                if !matches!(e, LoadError::Refused(_)) {
                                    lock(&failed).push(format!("{}: {e}", w.url));
                                }
                                w.fail(&e.to_string());
                            }
                        }
                    }
                });
            }
        });
        failed.into_inner().unwrap_or_default()
    }

    /// `document.cookie`, or with `all` the header, which also has the cookies scripts must not see.
    pub fn cookies(&self, url: &Url, all: bool) -> Option<String> {
        let jar = lock(&self.0.jar);
        let list: Vec<String> = jar
            .get(url.host_str()?)?
            .iter()
            .filter(|(_, c)| (all || !c.hidden) && (!c.secure || url.scheme() == "https" || private_host(url)))
            .map(|(k, c)| format!("{k}={}", c.value))
            .collect();
        (!list.is_empty()).then(|| list.join("; "))
    }

    pub fn keep(&self, url: &Url, set: &str, from_script: bool) {
        let mut parts = set.split(';').map(str::trim);
        let Some((name, value)) = parts.next().and_then(|p| p.split_once('=')) else { return };
        let flags: Vec<String> = parts.map(str::to_lowercase).collect();
        let hidden = flags.iter().any(|f| f == "httponly");
        let Some(host) = url.host_str() else { return };
        let mut jar = lock(&self.0.jar);
        let mine = jar.entry(host.to_string()).or_default();
        if from_script && (hidden || mine.get(name).is_some_and(|c| c.hidden)) {
            return;
        }
        if flags.iter().any(|f| f == "max-age=0" || f.starts_with("max-age=-") || f.contains("1970")) {
            mine.remove(name);
        } else if mine.len() < 100 && value.len() < 4096 {
            mine.insert(
                name.into(),
                Cookie { value: value.into(), hidden, secure: flags.iter().any(|f| f == "secure") },
            );
        }
    }
}
