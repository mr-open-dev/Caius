//! The flame above the logo on the empty screen. It burns only while that screen is shown.
//! The flame is the classic cell fire: a hot row at the bottom, and each cell takes the heat of
//! a cell below it and cools a little. It needs one byte per cell, so it costs almost nothing.

use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use std::time::{SystemTime, UNIX_EPOCH};

/// The word CAIUS in ANSI Shadow lettering. Every row is 40 cells wide.
pub const WORD: [&str; 6] = [
    " ██████╗  █████╗  ██╗ ██╗   ██╗ ███████╗",
    "██╔════╝ ██╔══██╗ ██║ ██║   ██║ ██╔════╝",
    "██║      ███████║ ██║ ██║   ██║ ███████╗",
    "██║      ██╔══██║ ██║ ██║   ██║ ╚════██║",
    "╚██████╗ ██║  ██║ ██║ ╚██████╔╝ ███████║",
    " ╚═════╝ ╚═╝  ╚═╝ ╚═╝  ╚═════╝  ╚══════╝",
];

/// Width of the flame. It matches the word.
pub const WIDTH: usize = 40;
/// Rows of flame above the word.
pub const HEIGHT: usize = 8;

pub struct Fire {
    heat: [u8; WIDTH * HEIGHT],
    seed: u64,
}

impl Default for Fire {
    fn default() -> Self {
        Self::new()
    }
}

impl Fire {
    pub fn new() -> Self {
        let seed = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1;
        let mut fire = Fire { heat: [0; WIDTH * HEIGHT], seed };
        // Already burning when the screen first appears.
        for _ in 0..HEIGHT * 2 {
            fire.step();
        }
        fire
    }

    /// A small, fast random number generator (xorshift).
    fn random(&mut self) -> u32 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.seed = x;
        (x >> 32) as u32
    }

    /// Moves the flame on by one frame.
    pub fn step(&mut self) {
        let last = HEIGHT - 1;
        // The source: hottest in the middle, where the word is widest.
        for x in 0..WIDTH {
            let r = self.random();
            let middle = x.abs_diff(WIDTH / 2) < WIDTH / 4;
            self.heat[last * WIDTH + x] = if middle { 200 + (r % 56) as u8 } else { 90 + (r % 110) as u8 };
        }
        // Each cell takes the heat of a cell below (slightly to one side), and cools.
        for y in 0..last {
            for x in 0..WIDTH {
                let r = self.random();
                let from = (x as isize + (r % 3) as isize - 1).clamp(0, WIDTH as isize - 1) as usize;
                let below = self.heat[(y + 1) * WIDTH + from];
                let cool = ((r >> 8) % 13) as u8;
                self.heat[y * WIDTH + x] = below.saturating_sub(cool);
            }
        }
    }

    /// The flame as text lines, one character per cell, coloured by heat.
    pub fn rows(&self) -> Vec<Line<'static>> {
        (0..HEIGHT)
            .map(|y| {
                let spans: Vec<Span<'static>> = (0..WIDTH)
                    .map(|x| {
                        let (ch, color) = cell(self.heat[y * WIDTH + x]);
                        Span::styled(ch, Style::new().fg(color))
                    })
                    .collect();
                Line::from(spans)
            })
            .collect()
    }
}

/// The character and colour for a heat value: black, then red, orange, yellow and white.
fn cell(heat: u8) -> (&'static str, Color) {
    let t = u16::from(heat);
    let (r, g, b) = if t < 96 {
        (t * 255 / 96, 0, 0)
    } else if t < 192 {
        (255, (t - 96) * 255 / 96, 0)
    } else {
        (255, 255, (t - 192) * 255 / 63)
    };
    let ch = match heat {
        0..=24 => " ",
        25..=70 => "\u{2591}",
        71..=130 => "\u{2592}",
        131..=190 => "\u{2593}",
        _ => "\u{2588}",
    };
    (ch, Color::Rgb(r.min(255) as u8, g.min(255) as u8, b.min(255) as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_is_one_width() {
        for row in WORD {
            assert_eq!(row.chars().count(), WIDTH);
        }
    }

    #[test]
    fn the_flame_burns_and_stays_in_range() {
        let mut fire = Fire::new();
        fire.step();
        assert!(fire.heat[(HEIGHT - 1) * WIDTH + WIDTH / 2] >= 200);
        assert!(fire.heat.iter().any(|&h| h > 0 && h < 200));
        assert_eq!(fire.rows().len(), HEIGHT);
    }
}
