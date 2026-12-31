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
        let selection_bg = theme.selection_background;
        let selection_fg = theme.selection_foreground;

        Self {
            accent: rgb(accent),
            accent_fg: rgb(contrast_color(accent, bg, fg)),
            text: rgb(fg),
            text_secondary: rgb(blend(fg, bg, 0.80)),
            text_muted: rgb(blend(fg, bg, 0.58)),
            border: rgb(blend(fg, bg, 0.34)),
            divider: rgb(blend(fg, bg, 0.22)),
            track: rgb(blend(fg, bg, 0.16)),
            sel_bg: rgb(selection_bg),
            pill_bg: rgb(selection_bg),
            pill_fg: rgb(selection_fg),
            keycap_bg: rgb(selection_bg),
            keycap_fg: rgb(selection_fg),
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
    use super::Palette;
    use crate::ThemePreview;

    #[test]
    fn palette_uses_theme_colors() {
        let preview = ThemePreview {
            background: [20, 30, 40],
            foreground: [230, 235, 240],
            selection_background: [60, 70, 90],
            selection_foreground: [250, 250, 250],
            cursor_background: [200, 200, 200],
            cursor_foreground: [10, 10, 10],
            normal: [
                [10, 10, 10],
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
        let palette = Palette::from_preview(&preview);
        assert_eq!(palette.text, ratatui::style::Color::Rgb(230, 235, 240));
        assert_eq!(palette.accent, ratatui::style::Color::Rgb(60, 190, 90));
        assert_eq!(palette.info, ratatui::style::Color::Rgb(40, 180, 200));
        assert_eq!(palette.warn, ratatui::style::Color::Rgb(220, 190, 40));
        assert_eq!(palette.error, ratatui::style::Color::Rgb(200, 40, 40));
        assert_eq!(palette.sel_bg, ratatui::style::Color::Rgb(60, 70, 90));
    }
}
