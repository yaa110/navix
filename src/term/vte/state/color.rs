use std::sync::atomic::{AtomicU64, Ordering};

use super::super::types::ColorEntry;

/// Packed live terminal theme colors shared lock-free from the GUI thread to
/// PTY worker threads so `OSC 10;?`, `OSC 11;?`, and `CSI ? 996 n` always
/// report the real active theme foreground, background, and dark/light mode.
///
/// Layout: `(1 << 49) | (is_dark << 48) | (fg_r << 40) | (fg_g << 32) | (fg_b << 24)
///          | (bg_r << 16) | (bg_g << 8) | bg_b`.
static THEME_COLOR_SCHEME: AtomicU64 = AtomicU64::new(0);
static THEME_COLOR_GEN: AtomicU64 = AtomicU64::new(0);

const DEFAULT_FG_RGB: (u8, u8, u8) = (229, 229, 229);
const DEFAULT_BG_RGB: (u8, u8, u8) = (26, 26, 26);

/// Publishes the active terminal theme's dark/light flag and primary fg/bg
/// sRGB bytes so all PTY handlers answer OSC 10/11 and DSR 996 accurately.
pub fn publish_theme_colors(is_dark: bool, fg: (u8, u8, u8), bg: (u8, u8, u8)) {
    let packed = (1u64 << 49)
        | (u64::from(is_dark) << 48)
        | ((fg.0 as u64) << 40)
        | ((fg.1 as u64) << 32)
        | ((fg.2 as u64) << 24)
        | ((bg.0 as u64) << 16)
        | ((bg.1 as u64) << 8)
        | (bg.2 as u64);
    THEME_COLOR_SCHEME.store(packed, Ordering::Release);
    THEME_COLOR_GEN.fetch_add(1, Ordering::AcqRel);
}

/// Snapshot of `(is_dark, default_fg_rgb, default_bg_rgb, generation)`.
pub type ThemeColorSnapshot = (bool, (u8, u8, u8), (u8, u8, u8), u64);

/// Returns `(is_dark, default_fg, default_bg, gen)` from the latest published
/// theme, or sensible dark-theme defaults before the GUI publishes.
pub fn current_theme_colors() -> ThemeColorSnapshot {
    let cur_gen = THEME_COLOR_GEN.load(Ordering::Acquire);
    let packed = THEME_COLOR_SCHEME.load(Ordering::Acquire);
    if packed & (1u64 << 49) == 0 {
        return (true, DEFAULT_FG_RGB, DEFAULT_BG_RGB, cur_gen);
    }
    let is_dark = ((packed >> 48) & 1) != 0;
    let fg = (
        ((packed >> 40) & 0xff) as u8,
        ((packed >> 32) & 0xff) as u8,
        ((packed >> 24) & 0xff) as u8,
    );
    let bg = (
        ((packed >> 16) & 0xff) as u8,
        ((packed >> 8) & 0xff) as u8,
        (packed & 0xff) as u8,
    );
    (is_dark, fg, bg, cur_gen)
}

#[derive(Clone, Debug)]
pub struct ColorState {
    pub palette: [ColorEntry; 256],
    pub highlight_bg: Option<(u8, u8, u8)>,
    pub highlight_fg: Option<(u8, u8, u8)>,
    pub default_fg: (u8, u8, u8),
    pub default_bg: (u8, u8, u8),
    pub is_dark_scheme: bool,
    pub theme_gen: u64,
}

impl Default for ColorState {
    fn default() -> Self {
        let (is_dark_scheme, default_fg, default_bg, theme_gen) = current_theme_colors();
        Self {
            palette: Self::xterm_palette(),
            highlight_bg: None,
            highlight_fg: None,
            default_fg,
            default_bg,
            is_dark_scheme,
            theme_gen,
        }
    }
}

impl ColorState {
    /// Refreshes `is_dark_scheme`, `default_fg`, and `default_bg` if the GUI
    /// has published a newer theme/appearance since the last sync.
    pub fn sync_theme(&mut self) {
        let cur_gen = THEME_COLOR_GEN.load(Ordering::Acquire);
        if cur_gen != self.theme_gen {
            let (is_dark, fg, bg, latest_gen) = current_theme_colors();
            self.is_dark_scheme = is_dark;
            self.default_fg = fg;
            self.default_bg = bg;
            self.theme_gen = latest_gen;
        }
    }
    /// XTerm-compatible 256-colour palette.
    pub fn xterm_palette() -> [ColorEntry; 256] {
        let mut p = [ColorEntry::default(); 256];

        // ANSI 16 colours
        p[0] = ColorEntry { r: 0, g: 0, b: 0 };
        p[1] = ColorEntry { r: 187, g: 0, b: 0 };
        p[2] = ColorEntry { r: 0, g: 187, b: 0 };
        p[3] = ColorEntry {
            r: 187,
            g: 187,
            b: 0,
        };
        p[4] = ColorEntry { r: 0, g: 0, b: 187 };
        p[5] = ColorEntry {
            r: 187,
            g: 0,
            b: 187,
        };
        p[6] = ColorEntry {
            r: 0,
            g: 187,
            b: 187,
        };
        p[7] = ColorEntry {
            r: 187,
            g: 187,
            b: 187,
        };
        p[8] = ColorEntry {
            r: 85,
            g: 85,
            b: 85,
        };
        p[9] = ColorEntry {
            r: 255,
            g: 85,
            b: 85,
        };
        p[10] = ColorEntry {
            r: 85,
            g: 255,
            b: 85,
        };
        p[11] = ColorEntry {
            r: 255,
            g: 255,
            b: 85,
        };
        p[12] = ColorEntry {
            r: 85,
            g: 85,
            b: 255,
        };
        p[13] = ColorEntry {
            r: 255,
            g: 85,
            b: 255,
        };
        p[14] = ColorEntry {
            r: 85,
            g: 255,
            b: 255,
        };
        p[15] = ColorEntry {
            r: 255,
            g: 255,
            b: 255,
        };

        // 6×6×6 colour cube
        for i in 0..=5u8 {
            for j in 0..=5u8 {
                for k in 0..=5u8 {
                    let idx = 16 + (i as usize) * 36 + (j as usize) * 6 + (k as usize);
                    p[idx] = ColorEntry {
                        r: if i == 0 { 0 } else { i * 40 + 55 },
                        g: if j == 0 { 0 } else { j * 40 + 55 },
                        b: if k == 0 { 0 } else { k * 40 + 55 },
                    };
                }
            }
        }

        // Grayscale ramp
        for i in 232..=255u8 {
            let v = (i as usize - 232) * 10 + 8;
            p[i as usize] = ColorEntry {
                r: v as u8,
                g: v as u8,
                b: v as u8,
            };
        }

        p
    }
}
