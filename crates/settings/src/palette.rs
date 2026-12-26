use ratatui::style::Color;

/// Adaptive color palette for the settings TUI (dark and light terminal themes).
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
    /// Returns the dark or light palette depending on `is_dark`.
    #[must_use]
    pub const fn for_mode(is_dark: bool) -> Self {
        if is_dark { Self::dark() } else { Self::light() }
    }

    /// Palette tuned for dark terminal backgrounds.
    #[must_use]
    pub const fn dark() -> Self {
        Self {
            accent: Color::Rgb(74, 222, 128),
            accent_fg: Color::Rgb(15, 20, 24),
            text: Color::White,
            text_secondary: Color::Rgb(205, 211, 222),
            text_muted: Color::Rgb(140, 148, 162),
            border: Color::Rgb(68, 76, 88),
            divider: Color::Rgb(50, 56, 68),
            track: Color::Rgb(45, 50, 60),
            sel_bg: Color::Rgb(36, 43, 56),
            pill_bg: Color::Rgb(50, 56, 68),
            pill_fg: Color::Rgb(180, 186, 198),
            keycap_bg: Color::Rgb(46, 54, 70),
            keycap_fg: Color::Rgb(236, 240, 248),
            modal_bg: Color::Rgb(22, 26, 34),
            info: Color::Cyan,
            info_fg: Color::Rgb(15, 20, 24),
            warn: Color::Rgb(250, 204, 21),
            warn_fg: Color::Rgb(20, 18, 10),
            error: Color::LightRed,
        }
    }

    /// Palette tuned for light terminal backgrounds (WCAG AA+ contrast).
    #[must_use]
    pub const fn light() -> Self {
        Self {
            accent: Color::Rgb(22, 138, 66),
            accent_fg: Color::Rgb(255, 255, 255),
            text: Color::Rgb(24, 28, 36),
            text_secondary: Color::Rgb(55, 65, 81),
            text_muted: Color::Rgb(100, 110, 126),
            border: Color::Rgb(176, 184, 196),
            divider: Color::Rgb(206, 213, 222),
            track: Color::Rgb(204, 211, 222),
            sel_bg: Color::Rgb(219, 230, 244),
            pill_bg: Color::Rgb(222, 228, 237),
            pill_fg: Color::Rgb(71, 85, 105),
            keycap_bg: Color::Rgb(222, 228, 238),
            keycap_fg: Color::Rgb(30, 41, 59),
            modal_bg: Color::Rgb(246, 248, 251),
            info: Color::Rgb(2, 119, 189),
            info_fg: Color::Rgb(255, 255, 255),
            warn: Color::Rgb(180, 110, 0),
            warn_fg: Color::Rgb(255, 255, 255),
            error: Color::Rgb(200, 30, 30),
        }
    }
}
