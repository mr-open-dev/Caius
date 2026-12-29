//! Time as pages see it. It can be moved forward, so that a page which waits two seconds before it
//! shows something is ready at once for an agent.

use std::cell::Cell;
use std::sync::OnceLock;

static SOURCE: OnceLock<fn() -> f64> = OnceLock::new();

thread_local! {
    static AHEAD: Cell<f64> = const { Cell::new(0.0) };
}

/// Where the time comes from in WebAssembly, in milliseconds. The desktop needs no call.
pub fn set_source(f: fn() -> f64) {
    let _ = SOURCE.set(f);
}

/// Real milliseconds since the start.
pub fn real() -> f64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        if SOURCE.get().is_none() {
            return START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() * 1000.0;
        }
    }
    SOURCE.get().map_or(0.0, |f| f())
}

/// Milliseconds on the clock of the page.
pub fn now() -> f64 {
    real() + AHEAD.with(Cell::get)
}

/// Jumps forward to `to`.
pub fn skip_to(to: f64) {
    let gap = to - now();
    if gap > 0.0 {
        AHEAD.with(|a| a.set(a.get() + gap));
    }
}
