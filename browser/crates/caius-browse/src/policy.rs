//! What a page, a script and an agent may load. Every request passes through here, redirects too.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use url::{Host, Url};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scripts {
    Off,
    /// Only on this computer: the app you are building. Other sites need your permission, one by one.
    OwnApps,
    On,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    Person,
    Agent,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Go(Url),
    /// Someone has to say yes first. The text says to what.
    Ask(String),
    No(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    pub scripts: Scripts,
    /// Hosts where the person turned scripts on.
    pub script_hosts: BTreeSet<String>,
    /// Private addresses the agent may open without asking, such as `localhost:5173`.
    pub agent_private: BTreeSet<String>,
    /// Folders whose files may be opened with `file:`.
    pub folders: Vec<PathBuf>,
    /// Use https even when the address says http. Private addresses are left as they are.
    pub https_first: bool,
    pub block_trackers: bool,
    /// Largest single file, in bytes.
    pub max_bytes: u64,
    /// Most files one page may load.
    pub max_files: usize,
    pub timeout_secs: u64,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            scripts: Scripts::OwnApps,
            script_hosts: BTreeSet::new(),
            agent_private: BTreeSet::new(),
            folders: vec![],
            https_first: true,
            block_trackers: true,
            max_bytes: 24 * 1024 * 1024,
            max_files: 400,
            timeout_secs: 20,
        }
    }
}

/// Measurement and advertising hosts. A page works the same without them, only faster.
const TRACKERS: &[&str] = &[
    "google-analytics.com",
    "googletagmanager.com",
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "adservice.google.com",
    "connect.facebook.net",
    "hotjar.com",
    "clarity.ms",
    "segment.io",
    "segment.com",
    "mixpanel.com",
    "amplitude.com",
    "fullstory.com",
    "scorecardresearch.com",
    "quantserve.com",
    "criteo.com",
    "criteo.net",
    "taboola.com",
    "outbrain.com",
    "adnxs.com",
    "rubiconproject.com",
    "pubmatic.com",
    "amazon-adsystem.com",
    "bat.bing.com",
    "ads-twitter.com",
    "analytics.tiktok.com",
    "snap.licdn.com",
    "px.ads.linkedin.com",
    "newrelic.com",
    "nr-data.net",
    "moatads.com",
    "chartbeat.com",
    "mouseflow.com",
    "heap.io",
    "intercom.io",
    "branch.io",
    "appsflyer.com",
    "matomo.cloud",
    "plausible.io",
    "cloudflareinsights.com",
    "sentry-cdn.com",
    "statcounter.com",
    "yandex.ru",
    "adroll.com",
    "bluekai.com",
];

/// Addresses that lead into this computer or the network it is in.
pub fn private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_broadcast()
                || a == 0
                || a >= 224
                || a == 100 && (64..128).contains(&b)
                || [a, b, c] == [192, 0, 0]
                || a == 198 && (18..20).contains(&b)
        }
        IpAddr::V6(v) => {
            let s = v.segments();
            let inside = |hi: u16, lo: u16| {
                private_ip(IpAddr::V4(Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8)))
            };
            v.is_loopback() || v.is_unspecified() || s[0] & 0xfe00 == 0xfc00 || s[0] & 0xffc0 == 0xfe80 || s[0] & 0xff00 == 0xff00
                // IPv4 addresses in disguise: ::ffff:127.0.0.1, 64:ff9b::7f00:1 and 2002:7f00:1::
                || s[..5] == [0; 5] && (s[5] == 0xffff || s[5] == 0) && inside(s[6], s[7])
                || s[0] == 0x64 && s[1] == 0xff9b && inside(s[6], s[7])
                || s[0] == 0x2002 && inside(s[1], s[2])
        }
    }
}

pub fn private_host(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(v)) => private_ip(v.into()),
        Some(Host::Ipv6(v)) => private_ip(v.into()),
        Some(Host::Domain(d)) => {
            let d = d.trim_end_matches('.').to_lowercase();
            !d.contains('.')
                || [".localhost", ".local", ".internal", ".lan", ".home", ".home.arpa", ".corp", ".intranet"]
                    .iter()
                    .any(|s| d.ends_with(s))
        }
        None => false,
    }
}

fn place(url: &Url) -> String {
    let h = url.host_str().unwrap_or("");
    url.port().map_or(h.to_string(), |p| format!("{h}:{p}"))
}

impl Policy {
    fn cleaned(&self, url: &Url) -> Url {
        let mut u = url.clone();
        // `https://bank.example@evil.example/` shows one name and opens another.
        let _ = u.set_username("");
        let _ = u.set_password(None);
        if self.https_first && u.scheme() == "http" && !private_host(&u) && u.port().is_none() {
            let _ = u.set_scheme("https");
        }
        u
    }

    /// A web page has no files to open.
    #[cfg(target_arch = "wasm32")]
    fn folder_file(&self, _: &Url) -> bool {
        false
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn folder_file(&self, url: &Url) -> bool {
        let Ok(p) = url.to_file_path() else { return false };
        // The real path counts, so a link inside the folder cannot lead out of it.
        let Ok(p) = p.canonicalize() else { return false };
        self.folders.iter().any(|f| f.canonicalize().is_ok_and(|f| p.starts_with(f)))
    }

    /// May this address be opened as a page?
    pub fn page(&self, url: &Url, who: Who) -> Verdict {
        match url.scheme() {
            "about" => Verdict::Go(url.clone()),
            "http" | "https" => {
                if private_host(url) && who == Who::Agent && !self.agent_private.contains(&place(url)) {
                    return Verdict::Ask(format!("Open {}, which is on this computer or in its network", place(url)));
                }
                Verdict::Go(self.cleaned(url))
            }
            "file" if self.folder_file(url) => Verdict::Go(url.clone()),
            "file" => Verdict::No("This file is outside the project folder.".into()),
            s => Verdict::No(format!("Addresses that start with {s}: are not opened.")),
        }
    }

    /// May the page at `page` load `url`?
    pub fn part(&self, page: &Url, url: &Url) -> Verdict {
        match url.scheme() {
            "data" => return Verdict::Go(url.clone()),
            "file" => {
                return if page.scheme() == "file" && self.folder_file(url) {
                    Verdict::Go(url.clone())
                } else {
                    Verdict::No("A page may not read files.".into())
                };
            }
            "http" | "https" => {}
            s => return Verdict::No(format!("{s}: is not loaded.")),
        }
        // A public page has no business in your network. This also stops attacks on routers and local servers.
        if private_host(url) && !private_host(page) && page.scheme() != "file" {
            return Verdict::No(format!("{} is in your own network and the page is not.", place(url)));
        }
        let host = url.host_str().unwrap_or("").to_lowercase();
        if self.block_trackers && TRACKERS.iter().any(|t| host == *t || host.ends_with(&format!(".{t}"))) {
            return Verdict::No(format!("{host} follows people across sites."));
        }
        Verdict::Go(self.cleaned(url))
    }

    pub fn scripts_on(&self, url: &Url) -> bool {
        match self.scripts {
            Scripts::Off => false,
            Scripts::On => true,
            Scripts::OwnApps => {
                url.scheme() == "file"
                    || url.scheme() == "about"
                    || private_host(url)
                    || url.host_str().is_some_and(|h| self.script_hosts.contains(h))
            }
        }
    }
}

/// What someone types into the address bar: an address, or words to search for.
pub fn typed(text: &str, search: &str) -> Option<Url> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let word = |t: &str| {
        let host = t.split(['/', '?', '#']).next().unwrap_or("");
        let name = host.split(':').next().unwrap_or("");
        !t.contains(char::is_whitespace)
            && (name == "localhost"
                || name.parse::<IpAddr>().is_ok()
                || name.contains('.')
                    && !name.ends_with('.')
                    && name.rsplit('.').next().is_some_and(|e| e.len() > 1 && e.chars().all(char::is_alphabetic)))
    };
    if word(t) {
        let near = Url::parse(&format!("http://{t}")).ok()?;
        return if private_host(&near) { Some(near) } else { Url::parse(&format!("https://{t}")).ok() };
    }
    if let Ok(u) = Url::parse(t)
        && matches!(u.scheme(), "http" | "https" | "file" | "about")
    {
        return Some(u);
    }
    let q: String = url::form_urlencoded::byte_serialize(t.as_bytes()).collect();
    Url::parse(&search.replace("{q}", &q)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn private_addresses_are_seen_through_every_spelling() {
        for a in [
            "http://127.0.0.1",
            "http://localhost:3000",
            "http://2130706433",
            "http://0x7f.1",
            "http://[::1]",
            "http://[::ffff:10.0.0.1]",
            "http://192.168.1.1",
            "http://169.254.169.254",
            "http://100.64.0.1",
            "http://printer",
            "http://nas.local",
            "http://0.0.0.0",
            "http://[fd00::1]",
            "http://[64:ff9b::7f00:1]",
            "http://[2002:7f00:1::]",
        ] {
            assert!(private_host(&u(a)), "{a}");
        }
        for a in ["https://example.com", "http://8.8.8.8", "http://[2606:4700::1111]", "https://localhost.example.com"]
        {
            assert!(!private_host(&u(a)), "{a}");
        }
    }

    #[test]
    fn a_public_page_cannot_reach_into_the_network() {
        let p = Policy::default();
        assert!(matches!(p.part(&u("https://example.com"), &u("http://192.168.1.1/reboot")), Verdict::No(_)));
        assert!(matches!(p.part(&u("http://localhost:3000"), &u("http://localhost:3001/api")), Verdict::Go(_)));
        assert!(matches!(p.part(&u("https://example.com"), &u("file:///etc/passwd")), Verdict::No(_)));
        assert!(matches!(
            p.part(&u("https://example.com"), &u("https://www.google-analytics.com/x.js")),
            Verdict::No(_)
        ));
        assert!(matches!(
            p.part(&u("https://example.com"), &u("https://notgoogle-analytics.com/x.js")),
            Verdict::Go(_)
        ));
    }

    #[test]
    fn agents_ask_before_they_open_something_private() {
        let mut p = Policy::default();
        let app = u("http://localhost:5173/");
        assert!(matches!(p.page(&app, Who::Agent), Verdict::Ask(_)));
        assert!(matches!(p.page(&app, Who::Person), Verdict::Go(_)));
        p.agent_private.insert("localhost:5173".into());
        assert!(matches!(p.page(&app, Who::Agent), Verdict::Go(_)));
        assert!(matches!(p.page(&u("http://localhost:6379/"), Who::Agent), Verdict::Ask(_)));
        assert!(matches!(p.page(&u("javascript:alert(1)"), Who::Person), Verdict::No(_)));
        assert!(matches!(p.page(&u("file:///etc/passwd"), Who::Person), Verdict::No(_)));
    }

    #[test]
    fn addresses_are_cleaned_and_scripts_stay_off_for_strangers() {
        let p = Policy::default();
        assert_eq!(
            p.page(&u("http://bank.example@evil.example/x"), Who::Person),
            Verdict::Go(u("https://evil.example/x"))
        );
        assert_eq!(p.page(&u("http://localhost:8080/"), Who::Person), Verdict::Go(u("http://localhost:8080/")));
        assert!(p.scripts_on(&u("http://localhost:5173")) && !p.scripts_on(&u("https://example.com")));
    }

    #[test]
    fn typing_finds_addresses_and_searches() {
        let s = "https://search.example/?q={q}";
        assert_eq!(typed("localhost:5173", s), Some(u("http://localhost:5173/")));
        assert_eq!(typed("docs.rs/serde", s), Some(u("https://docs.rs/serde")));
        assert_eq!(typed("rust traits & lifetimes", s), Some(u("https://search.example/?q=rust+traits+%26+lifetimes")));
        assert_eq!(typed("what is 3.5", s), Some(u("https://search.example/?q=what+is+3.5")));
        assert_eq!(typed("  ", s), None);
    }
}
