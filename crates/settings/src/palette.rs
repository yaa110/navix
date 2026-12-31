use ratatui::style::Color;

use crate::host::ThemePreview;

/// UI palette derived from the active terminal theme for the settings TUI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub accent: Color,
    pub accent_fg: Color,
    pub text: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub border: Color,
    pub divider: Color,
    pub track: Color,
    pub sel_bg: Color,
    pub pill_bg: Color,
    pub pill_fg: Color,
    pub keycap_bg: Color,
    pub keycap_fg: Color,
    pub modal_bg: Color,
    pub info: Color,
    pub info_fg: Color,
    pub warn: Color,
    pub warn_fg: Color,
    pub error: Color,
}

const SELECTION_TINT: f32 = 0.14;
const PILL_TINT: f32 = 0.12;
const KEYCAP_TINT: f32 = 0.16;

impl Palette {
    /// Builds every UI color from the active terminal theme preview.
    #[must_use]
    pub fn from_preview(theme: &ThemePreview) -> Self {
        let bg = theme.background;
        let fg = theme.foreground;
        let accent = theme.normal[2];
        let info = theme.normal[6];
        let warn = theme.normal[3];
        let error = theme.normal[1];
        let sel_bg = blend(fg, bg, SELECTION_TINT);
        let pill_bg = blend(fg, bg, PILL_TINT);
        let keycap_bg = blend(fg, bg, KEYCAP_TINT);

        Self {
            accent: rgb(accent),
            accent_fg: rgb(contrast_color(accent, bg, fg)),
            text: rgb(fg),
            text_secondary: rgb(blend(fg, bg, 0.80)),
            text_muted: rgb(blend(fg, bg, 0.58)),
            border: rgb(blend(fg, bg, 0.34)),
            divider: rgb(blend(fg, bg, 0.22)),
            track: rgb(blend(fg, bg, 0.16)),
            sel_bg: rgb(sel_bg),
            pill_bg: rgb(pill_bg),
            pill_fg: rgb(fg),
            keycap_bg: rgb(keycap_bg),
            keycap_fg: rgb(fg),
            modal_bg: rgb(blend(fg, bg, 0.06)),
            info: rgb(info),
            info_fg: rgb(contrast_color(info, bg, fg)),
            warn: rgb(warn),
            warn_fg: rgb(contrast_color(warn, bg, fg)),
            error: rgb(error),
        }
    }
}

fn rgb(color: [u8; 3]) -> Color {
    Color::Rgb(color[0], color[1], color[2])
}

fn blend(fg: [u8; 3], bg: [u8; 3], amount: f32) -> [u8; 3] {
    let amount = amount.clamp(0.0, 1.0);
    let mix =
        |fg: u8, bg: u8| (f32::from(fg) * amount + f32::from(bg) * (1.0 - amount)).round() as u8;
    [mix(fg[0], bg[0]), mix(fg[1], bg[1]), mix(fg[2], bg[2])]
}

fn srgb_to_linear(channel: u8) -> f32 {
    let value = f32::from(channel) / 255.0;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(color: [u8; 3]) -> f32 {
    0.2126 * srgb_to_linear(color[0])
        + 0.7152 * srgb_to_linear(color[1])
        + 0.0722 * srgb_to_linear(color[2])
}

fn contrast_ratio(a: [u8; 3], b: [u8; 3]) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn contrast_color(color: [u8; 3], bg: [u8; 3], fg: [u8; 3]) -> [u8; 3] {
    if contrast_ratio(color, bg) >= contrast_ratio(color, fg) {
        bg
    } else {
        fg
    }
}

#[cfg(test)]
mod tests {
    use super::{Palette, SELECTION_TINT, blend};
    use crate::ThemePreview;

    fn preview(bg: [u8; 3], fg: [u8; 3], selection_bg: [u8; 3]) -> ThemePreview {
        let mut preview = ThemePreview {
            background: bg,
            foreground: fg,
            selection_background: selection_bg,
            selection_foreground: [255, 255, 255],
            cursor_background: fg,
            cursor_foreground: bg,
            normal: [
                [0, 0, 0],
                [200, 40, 40],
                [60, 190, 90],
                [220, 190, 40],
                [70, 110, 220],
                [170, 80, 200],
                [40, 180, 200],
                [235, 235, 235],
            ],
            bright: [[0; 3]; 8],
        };
        preview.normal[0] = fg;
        preview
    }

    #[test]
    fn palette_uses_theme_colors() {
        let preview = preview([20, 30, 40], [230, 235, 240], [60, 70, 90]);
        let palette = Palette::from_preview(&preview);
        assert_eq!(palette.text, ratatui::style::Color::Rgb(230, 235, 240));
        assert_eq!(palette.accent, ratatui::style::Color::Rgb(60, 190, 90));
        assert_eq!(palette.info, ratatui::style::Color::Rgb(40, 180, 200));
        assert_eq!(palette.warn, ratatui::style::Color::Rgb(220, 190, 40));
        assert_eq!(palette.error, ratatui::style::Color::Rgb(200, 40, 40));
        let selection = blend([230, 235, 240], [20, 30, 40], SELECTION_TINT);
        assert_eq!(
            palette.sel_bg,
            ratatui::style::Color::Rgb(selection[0], selection[1], selection[2])
        );
        assert_ne!(palette.sel_bg, ratatui::style::Color::Rgb(60, 70, 90));
    }

    #[test]
    fn selection_and_pill_surfaces_follow_theme_tone_not_terminal_selection() {
        let dark = Palette::from_preview(&preview([33, 37, 43], [230, 230, 230], [57, 62, 71]));
        let light = Palette::from_preview(&preview([255, 255, 255], [31, 35, 40], [31, 35, 40]));

        assert_ne!(dark.sel_bg, light.sel_bg);
        assert_ne!(dark.pill_bg, light.pill_bg);
        assert_ne!(dark.keycap_bg, light.keycap_bg);
        assert_ne!(dark.sel_bg, ratatui::style::Color::Rgb(31, 35, 40));
        assert_eq!(light.pill_fg, light.text);
        assert_eq!(light.keycap_fg, light.text);
        let ratatui::style::Color::Rgb(r, g, b) = light.sel_bg else {
            panic!("selection background must be an RGB color");
        };
        assert!(
            r > 150 && g > 150 && b > 150,
            "light selection surface must stay light"
        );
    }
}
