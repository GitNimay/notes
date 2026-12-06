//! Note themes (window colors) and text accent colors.

use std::sync::LazyLock;

/// (name, background, is_light)
const THEMES: [(&str, u32, bool); 11] = [
    ("OLED", 0x000000, false),
    ("Charcoal", 0x171717, false),
    ("Midnight", 0x151A23, false),
    ("Sienna", 0x2B1F1A, false),
    ("Paper", 0xF7F5F0, true),
    ("Lemon", 0xFFF1A8, true),
    ("Mint", 0xD4F0C8, true),
    ("Sky", 0xD3E7F8, true),
    ("Blush", 0xF8D5DF, true),
    ("Lavender", 0xE4DBF7, true),
    ("Peach", 0xFFDCBC, true),
];

/// Charcoal, the default.
pub const DEFAULT_THEME: usize = 1;

const INK_DARK: u32 = 0xF2E8D8;
const INK_LIGHT: u32 = 0x2A2622;

/// (name, variant for dark backgrounds, variant for light backgrounds).
/// Text color index 0 is "Auto" (the theme's ink); index `n` selects `ACCENTS[n - 1]`.
const ACCENTS: [(&str, u32, u32); 5] = [
    ("Amber", 0xE3B865, 0x8A5A00),
    ("Sage", 0xA8C79A, 0x3F7A3A),
    ("Sky", 0x8FB8DE, 0x2F6DA8),
    ("Rose", 0xE09A9A, 0xB03A4A),
    ("Lavender", 0xB9A6E0, 0x6B4FB0),
];

pub const THEME_COUNT: usize = THEMES.len();
pub const TEXT_COLOR_COUNT: usize = ACCENTS.len() + 1;

/// All colors are `0xRRGGBB`.
#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: u32,
    pub ink: u32,
    pub dim: u32,
    pub border: u32,
    /// Hover and selection background.
    pub tint: u32,
    /// Idle dots and switch tracks.
    pub faint: u32,
    pub is_light: bool,
}

fn build_theme(index: usize) -> Theme {
    let (_, bg, is_light) = THEMES[index.min(THEME_COUNT - 1)];
    let ink = if is_light { INK_LIGHT } else { INK_DARK };
    if bg == 0 {
        // Pure black: derived blends would be too dark to see edges, hover and borders.
        return Theme {
            bg,
            ink,
            dim: 0x6E685F,
            border: 0x1F1F1F,
            tint: 0x161616,
            faint: 0x3A3835,
            is_light,
        };
    }
    Theme {
        bg,
        ink,
        dim: mix(bg, ink, 0.55),
        border: mix(bg, ink, 0.14),
        tint: mix(bg, ink, 0.08),
        faint: mix(bg, ink, 0.25),
        is_light,
    }
}

/// Every theme is a pure function of its index, so derive the blends once.
static THEME_CACHE: LazyLock<[Theme; THEME_COUNT]> =
    LazyLock::new(|| std::array::from_fn(build_theme));

pub fn theme(index: usize) -> Theme {
    THEME_CACHE[index.min(THEME_COUNT - 1)]
}

/// The text color for `index` on `theme`: Auto is the ink, accents pick the matching variant.
pub fn text_color(theme: &Theme, index: usize) -> u32 {
    match index.checked_sub(1).and_then(|i| ACCENTS.get(i)) {
        None => theme.ink,
        Some(&(_, dark, light)) => {
            if theme.is_light {
                light
            } else {
                dark
            }
        }
    }
}

/// Linear blend of two colors; `t` = 0 gives `a`, 1 gives `b`.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let channel = |shift: u32| {
        let (x, y) = (((a >> shift) & 0xFF) as f32, ((b >> shift) & 0xFF) as f32);
        ((x + (y - x) * t).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_blends_channels() {
        assert_eq!(mix(0x000000, 0xFFFFFF, 0.5), 0x808080);
        assert_eq!(mix(0x102030, 0xF0E0D0, 0.), 0x102030);
        assert_eq!(mix(0x102030, 0xF0E0D0, 1.), 0xF0E0D0);
    }

    #[test]
    fn text_colors_follow_theme_lightness() {
        let (dark, light) = (theme(DEFAULT_THEME), theme(4));
        assert_eq!(text_color(&dark, 0), INK_DARK);
        assert_eq!(text_color(&light, 0), INK_LIGHT);
        assert_eq!(text_color(&dark, 1), 0xE3B865);
        assert_eq!(text_color(&light, 1), 0x8A5A00);
        assert_eq!(text_color(&dark, 99), INK_DARK);
    }

    #[test]
    fn oled_is_black_and_default_is_charcoal() {
        let t = theme(0);
        assert_eq!((t.bg, t.is_light), (0, false));
        assert!(t.border > t.bg && t.tint > t.bg && t.dim > t.border);
        assert_eq!(THEMES[DEFAULT_THEME].0, "Charcoal");
    }
}
