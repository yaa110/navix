use std::sync::{
    RwLock,
    atomic::{AtomicU64, Ordering},
};

use super::super::types::ColorEntry;

/// Live terminal theme colors shared from the GUI thread to PTY worker threads
/// so `OSC 4;0..15;?`, `OSC 10;?`, `OSC 11;?`, and `CSI ? 996 n` always report
/// the real active theme palette, foreground, background, and dark/light mode.
#[derive(Clone, Copy, Debug)]
pub struct PublishedThemeColors {
    pub dark_scheme: bool,
    pub fg: (u8, u8, u8),
    pub bg: (u8, u8, u8),
    pub palette: [(u8, u8, u8); 16],
}

static THEME_COLORS: RwLock<Option<PublishedThemeColors>> = RwLock::new(None);
static THEME_COLOR_GEN: AtomicU64 = AtomicU64::new(0);

const DEFAULT_FG_RGB: (u8, u8, u8) = (229, 229, 229);
const DEFAULT_BG_RGB: (u8, u8, u8) = (26, 26, 26);

/// Publishes the active terminal theme's dark/light flag, primary fg/bg sRGB
/// bytes, and 16-color ANSI palette so all PTY handlers answer OSC 4/10/11 and
/// DSR 996 accurately.
pub fn publish_theme_colors(
    dark_scheme: bool,
    fg: (u8, u8, u8),
    bg: (u8, u8, u8),
    palette: [(u8, u8, u8); 16],
) {
    if let Ok(mut guard) = THEME_COLORS.write() {
        *guard = Some(PublishedThemeColors {
            dark_scheme,
            fg,
            bg,
            palette,
        });
    }
    THEME_COLOR_GEN.fetch_add(1, Ordering::AcqRel);
}

/// Snapshot of `(dark_scheme, default_fg_rgb, default_bg_rgb, optional_palette_16, generation)`.
pub type ThemeColorSnapshot = (
    bool,
    (u8, u8, u8),
    (u8, u8, u8),
    Option<[(u8, u8, u8); 16]>,
    u64,
);

/// Returns `(dark_scheme, default_fg, default_bg, palette_16, gen)` from the latest
/// published theme, or sensible dark-theme defaults before the GUI publishes.
pub fn current_theme_colors() -> ThemeColorSnapshot {
    let cur_gen = THEME_COLOR_GEN.load(Ordering::Acquire);
    if let Ok(guard) = THEME_COLORS.read()
        && let Some(colors) = *guard
    {
        return (
            colors.dark_scheme,
            colors.fg,
            colors.bg,
            Some(colors.palette),
            cur_gen,
        );
    }
    (true, DEFAULT_FG_RGB, DEFAULT_BG_RGB, None, cur_gen)
}

#[derive(Clone, Debug)]
pub struct ColorState {
    pub palette: [ColorEntry; 256],
    pub highlight_bg: Option<(u8, u8, u8)>,
    pub highlight_fg: Option<(u8, u8, u8)>,
    pub default_fg: (u8, u8, u8),
    pub default_bg: (u8, u8, u8),
    pub dark_scheme: bool,
    pub theme_gen: u64,
}

impl Default for ColorState {
    fn default() -> Self {
        let (dark_scheme, default_fg, default_bg, theme_palette, theme_gen) =
            current_theme_colors();
        let mut palette = Self::xterm_palette();
        if let Some(p16) = theme_palette {
            for (i, (r, g, b)) in p16.into_iter().enumerate() {
                palette[i] = ColorEntry { r, g, b };
            }
        }
        Self {
            palette,
            highlight_bg: None,
            highlight_fg: None,
            default_fg,
            default_bg,
            dark_scheme,
            theme_gen,
        }
    }
}

impl ColorState {
    /// Refreshes `dark_scheme`, `default_fg`, `default_bg`, and ANSI
    /// `palette[0..16]` if the GUI has published a newer theme since
    /// the last sync.
    pub fn sync_theme(&mut self) {
        let cur_gen = THEME_COLOR_GEN.load(Ordering::Acquire);
        if cur_gen != self.theme_gen {
            let (dark_scheme, fg, bg, theme_palette, latest_gen) = current_theme_colors();
            self.dark_scheme = dark_scheme;
            self.default_fg = fg;
            self.default_bg = bg;
            if let Some(p16) = theme_palette {
                for (i, (r, g, b)) in p16.into_iter().enumerate() {
                    self.palette[i] = ColorEntry { r, g, b };
                }
            }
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
