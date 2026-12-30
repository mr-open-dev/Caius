//! A page engine for Caius, in Rust from the HTML parser to the pixels.
//!
//! | Step | Done by |
//! |---|---|
//! | HTML | html5ever |
//! | CSS | Stylo, the style engine of Firefox |
//! | Layout and text | Taffy and Parley, put together by Blitz |
//! | Painting | Vello CPU, no graphics card needed |
//! | JavaScript | Boa, an interpreter without a just-in-time compiler |
//! | Network | rustls and ureq behind [`policy`] |
//!
//! This crate adds what makes it useful to an assistant: rules for what may be loaded, marking a part
//! of a page to ask about it ([`mark`]), reading and checking a page ([`read`], [`review`]), and tools
//! for an agent ([`tools`]).
#![forbid(unsafe_code)]

pub mod clock;
mod js;
pub mod mark;
#[cfg(feature = "net")]
pub mod net;
mod page;
pub mod policy;
pub mod queue;
pub mod read;
pub mod review;
#[cfg(feature = "net")]
pub mod tools;
pub mod video;

pub use blitz_dom::{FontContext, NodeId};
pub use js::{Answer, NoOutside, Outside, Request};
pub use keyboard_types::Modifiers;
pub use page::{Frame, Note, Page, Script, View};

/// Shortens text without cutting a character in half.
pub(crate) fn clip(s: &str, max: usize) -> &str {
    if s.len() <= max { s } else { &s[..s.floor_char_boundary(max)] }
}

/// The start of a text for a message to a person: whole words, and dots if something is missing.
pub(crate) fn quote(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let c = clip(s, max);
    format!("{}...", c.rfind(' ').filter(|i| *i > max / 2).map_or(c, |i| &c[..i]).trim_end())
}

pub(crate) fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The address of an empty page.
pub fn blank() -> url::Url {
    url::Url::parse("about:blank").unwrap_or_else(|_| unreachable!("a fixed address"))
}

/// Fonts from memory, for places without system fonts.
pub fn fonts(sans: Vec<u8>, serif: Vec<u8>, mono: Vec<u8>) -> FontContext {
    use fontique::{Blob, Collection, CollectionOptions, GenericFamily as G, SourceCache};
    let mut c = Collection::new(CollectionOptions { shared: false, system_fonts: false });
    let mut add = |file: Vec<u8>, uses: &[G]| {
        let ids: Vec<_> =
            c.register_fonts(Blob::new(std::sync::Arc::new(file)), None).into_iter().map(|f| f.0).collect();
        uses.iter().for_each(|g| c.set_generic_families(*g, ids.iter().copied()));
    };
    add(sans, &[G::SansSerif, G::SystemUi, G::UiSansSerif, G::Cursive, G::Fantasy]);
    add(serif, &[G::Serif, G::UiSerif]);
    add(mono, &[G::Monospace, G::UiMonospace]);
    FontContext { collection: c, source_cache: SourceCache::default() }
}

#[cfg(test)]
mod tests;
