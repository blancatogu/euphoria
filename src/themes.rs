//! euphoria's themes: base colours + an accent pair.
//!
//! When "colours follow the album art" is on, the accent comes from the cover
//! and the theme supplies everything else; when it's off, the theme's own
//! accent pair is used.

use crate::widgets::Ink;
use eframe::egui::Color32;

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    pub blurb: &'static str,
    pub ink: Ink,
    pub accent: (Color32, Color32),
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

#[allow(clippy::too_many_arguments)]
const fn dark(id: &'static str, name: &'static str, blurb: &'static str, bg: u32, panel: u32, text: u32, muted: u32, faint: u32, glow: f32, a: u32, b: u32) -> Theme {
    Theme {
        id,
        name,
        blurb,
        ink: Ink { bg: rgb(bg), panel: rgb(panel), text: rgb(text), muted: rgb(muted), faint: rgb(faint), overlay: Color32::WHITE, dark: true, glow },
        accent: (rgb(a), rgb(b)),
    }
}

#[allow(clippy::too_many_arguments)]
const fn light(id: &'static str, name: &'static str, blurb: &'static str, bg: u32, panel: u32, text: u32, muted: u32, faint: u32, glow: f32, a: u32, b: u32) -> Theme {
    Theme {
        id,
        name,
        blurb,
        ink: Ink { bg: rgb(bg), panel: rgb(panel), text: rgb(text), muted: rgb(muted), faint: rgb(faint), overlay: Color32::BLACK, dark: false, glow },
        accent: (rgb(a), rgb(b)),
    }
}

pub const THEMES: &[Theme] = &[
    dark("euphoria", "Euphoria", "Violet night, the original", 0x09080F, 0x08070E, 0xF2F0FA, 0x9C98B0, 0x5E5A70, 1.0, 0x8B7BFF, 0xFF6FD8),
    dark("midnight", "Midnight", "True black, barely-there glow (OLED)", 0x000000, 0x000000, 0xEDEDF0, 0x8E8E96, 0x55555C, 0.4, 0x9AA4FF, 0x6AE3FF),
    dark("neon", "Neon", "Hot pink and cyan, maximum glow", 0x07040D, 0x06030C, 0xFFFFFF, 0xA79BC0, 0x5F5578, 1.6, 0xFF2BD6, 0x2BF0FF),
    dark("aurora", "Aurora", "Northern lights teal and violet", 0x04110F, 0x031210, 0xE8FBF6, 0x8FB5AC, 0x4E7068, 1.1, 0x3CF0C0, 0x7A8CFF),
    dark("sunset", "Sunset", "Warm ember orange to rose", 0x140A0B, 0x130809, 0xFFF1EC, 0xC09A92, 0x7A5A55, 1.15, 0xFF8A3D, 0xFF3D7F),
    dark("ocean", "Ocean", "Deep blue with electric cyan", 0x050B18, 0x040A16, 0xEAF3FF, 0x8FA6C8, 0x52668A, 1.0, 0x3DB8FF, 0x5B6BFF),
    dark("forest", "Forest", "Moss dark with lime light", 0x07100A, 0x060E08, 0xEEF8EC, 0x9DB59A, 0x5A7056, 0.9, 0xA6F05A, 0x2FD98B),
    dark("mono", "Mono", "Black, white and nothing else", 0x0B0B0C, 0x0A0A0B, 0xF5F5F5, 0x9A9A9A, 0x5A5A5A, 0.5, 0xFFFFFF, 0xB8B8B8),
    light("daylight", "Daylight", "Bright lavender paper", 0xF4F2FA, 0xFFFFFF, 0x1B1726, 0x5E5875, 0x9C97AE, 0.55, 0x6A4BFF, 0xFF4FB8),
    light("sakura", "Sakura", "Soft blossom pink", 0xFBF2F4, 0xFFFFFF, 0x2A1A20, 0x7A5E66, 0xB39AA2, 0.6, 0xFF4F86, 0xFF9A5C),
];

pub fn get(id: &str) -> Theme {
    THEMES.iter().copied().find(|t| t.id == id).unwrap_or(THEMES[0])
}

pub fn next(id: &str) -> Theme {
    let i = THEMES.iter().position(|t| t.id == id).unwrap_or(0);
    THEMES[(i + 1) % THEMES.len()]
}

/// Album-art accents are tuned for dark backgrounds; deepen them on light themes so text stays readable.
pub fn fit_accent(pair: (Color32, Color32), ink: &Ink) -> (Color32, Color32) {
    if ink.dark {
        pair
    } else {
        let deepen = |c: Color32| crate::widgets::mix(c, Color32::BLACK, 0.28);
        (deepen(pair.0), deepen(pair.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: Color32) -> f32 {
        let f = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn every_theme_is_readable() {
        let mut ids = std::collections::HashSet::new();
        for t in THEMES {
            assert!(ids.insert(t.id), "duplicate id {}", t.id);
            // WCAG: body text >= 7:1 (AAA), secondary text >= 4.5:1 (AA).
            assert!(contrast(t.ink.text, t.ink.bg) >= 7.0, "{} text {:.1}", t.id, contrast(t.ink.text, t.ink.bg));
            assert!(contrast(t.ink.muted, t.ink.bg) >= 4.5, "{} muted {:.1}", t.id, contrast(t.ink.muted, t.ink.bg));
            assert_eq!(t.ink.dark, luminance(t.ink.bg) < 0.3, "{} dark flag", t.id);
        }
        assert_eq!(get("nope").id, "euphoria");
        assert_eq!(next("sakura").id, "euphoria");
    }
}
