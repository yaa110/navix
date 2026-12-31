use crate::{color::Color, gui::uniforms::ToolbarUniform, manifest::Theme};

/// Opacity used for secondary/dimmed UI elements in dark appearance.
pub const DIM_FOREGROUND_OPACITY_DARK: f32 = 0.7;
/// Opacity used for secondary/dimmed UI elements in light appearance.
pub const DIM_FOREGROUND_OPACITY_LIGHT: f32 = 0.8;
/// Opacity used for unselected pane borders and stacked-pane dividers in dark
/// appearance.
pub const UNSELECTED_PANE_BORDER_OPACITY_DARK: f32 = 0.5;
/// Opacity used for unselected pane borders and stacked-pane dividers in light
/// appearance.
pub const UNSELECTED_PANE_BORDER_OPACITY_LIGHT: f32 = 0.55;
/// Opacity used for the floating pane's bottom-right resize grip.
pub const FLOATING_PANE_RESIZE_ICON_OPACITY: f32 = 0.55;

/// Opacity used for hover surfaces across UI chrome, menus, and modals.
pub const HOVER_FOREGROUND_OPACITY: f32 = 0.05;
/// Stronger hover opacity used when primary text is dark or near black.
pub const HOVER_FOREGROUND_OPACITY_DARK_TEXT: f32 = 0.10;
/// Foreground luma below which the stronger dark-text hover opacity applies.
pub const DARK_FOREGROUND_LUMA_THRESHOLD: f32 = 0.25;
/// How much lighter a custom context menu is than the theme background.
pub const CONTEXT_MENU_BACKGROUND_LIGHTEN: f32 = 0.05;
/// Opacity of the custom context menu border in the primary foreground color.
pub const CONTEXT_MENU_BORDER_OPACITY: f32 = 0.50;
/// Opacity used for the active mode badge background in shortcuts overlays.
pub const MODE_BADGE_BACKGROUND_OPACITY: f32 = 0.40;
/// Stronger mode badge opacity when primary text is dark or near black.
pub const MODE_BADGE_BACKGROUND_OPACITY_DARK_TEXT: f32 = 0.80;
/// Keycap face opacity (primary foreground over the surface background).
pub const KEYCAP_FACE_OPACITY: f32 = 0.60;
/// Keycap border opacity.
pub const KEYCAP_BORDER_OPACITY: f32 = 0.78;
/// Keycap bottom lip opacity.
pub const KEYCAP_LIP_OPACITY: f32 = 0.35;
/// Keycap top sheen opacity, tinted with the surface background.
pub const KEYCAP_SHEEN_OPACITY: f32 = 0.18;

/// Primary foreground color of the active theme, converted for GPU use.
pub fn primary_foreground_rgba(theme: &Theme) -> [f32; 4] {
    (&theme.surface.primary.foreground).into()
}

/// Hover opacity for the theme: 10% when primary text is dark or near black,
/// otherwise 5%.
pub fn hover_foreground_opacity(theme: &Theme) -> f32 {
    if is_dark_primary_text(theme) {
        HOVER_FOREGROUND_OPACITY_DARK_TEXT
    } else {
        HOVER_FOREGROUND_OPACITY
    }
}

/// Whether the theme primary foreground is dark or near black.
pub fn is_dark_primary_text(theme: &Theme) -> bool {
    color_luma(&theme.surface.primary.foreground) < DARK_FOREGROUND_LUMA_THRESHOLD
}

/// Adaptive opacity for the shortcuts direct/prefix mode badge background.
pub fn mode_badge_background_opacity(theme: &Theme) -> f32 {
    if is_dark_primary_text(theme) {
        MODE_BADGE_BACKGROUND_OPACITY_DARK_TEXT
    } else {
        MODE_BADGE_BACKGROUND_OPACITY
    }
}

/// Hover surface color: primary foreground with adaptive 5% or 10% opacity.
pub fn hover_foreground_rgba(theme: &Theme) -> [f32; 4] {
    foreground_rgba_with_opacity(theme, hover_foreground_opacity(theme))
}

/// Custom context menu background: theme primary background lightened by 5%.
pub fn context_menu_background_rgba(theme: &Theme) -> [f32; 4] {
    let bg = &theme.surface.primary.background;
    let lighten = |channel: f32| {
        (channel + (1.0 - channel) * CONTEXT_MENU_BACKGROUND_LIGHTEN).clamp(0.0, 1.0)
    };
    Color {
        red: lighten(bg.red),
        green: lighten(bg.green),
        blue: lighten(bg.blue),
        alpha: 1.0,
    }
    .into()
}

/// Custom context menu border: primary foreground at 50% opacity.
pub fn context_menu_border_rgba(theme: &Theme) -> [f32; 4] {
    foreground_rgba_with_opacity(theme, CONTEXT_MENU_BORDER_OPACITY)
}

/// Multiplies an RGBA color's alpha by a relative opacity.
pub fn rgba_with_opacity(mut color: [f32; 4], opacity: f32) -> [f32; 4] {
    color[3] = (color[3] * opacity).clamp(0.0, 1.0);
    color
}

fn color_luma(color: &Color) -> f32 {
    0.2126 * color.red + 0.7152 * color.green + 0.0722 * color.blue
}

/// Darkest of the theme's primary foreground and background, used for icons,
/// shadows, and backdrops that need contrast against theme surfaces.
pub fn darkest_theme_rgba(theme: &Theme) -> [f32; 4] {
    let bg = &theme.surface.primary.background;
    let fg = &theme.surface.primary.foreground;
    let color = if color_luma(bg) <= color_luma(fg) {
        bg
    } else {
        fg
    };
    let mut rgba: [f32; 4] = color.into();
    rgba[3] = 1.0;
    rgba
}

/// Shadow/backdrop color derived from the darker theme surface color.
pub fn shadow_rgba(theme: &Theme, opacity: f32) -> [f32; 4] {
    rgba_with_opacity(darkest_theme_rgba(theme), opacity)
}

/// Primary foreground color scaled by a relative opacity.
pub fn foreground_rgba_with_opacity(theme: &Theme, opacity: f32) -> [f32; 4] {
    let mut color: Color = theme.surface.primary.foreground.clone();
    color.alpha = (color.alpha * opacity.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    color.into()
}

/// Opacity used for secondary/dimmed UI elements in the active appearance.
pub fn dim_foreground_opacity(is_dark: bool) -> f32 {
    if is_dark {
        DIM_FOREGROUND_OPACITY_DARK
    } else {
        DIM_FOREGROUND_OPACITY_LIGHT
    }
}

/// Dimmed primary foreground color used for unselected/secondary UI chrome.
pub fn dim_foreground_rgba(theme: &Theme, is_dark: bool) -> [f32; 4] {
    foreground_rgba_with_opacity(theme, dim_foreground_opacity(is_dark))
}

/// Opacity used for unselected pane borders and stacked-pane dividers in the
/// active appearance.
pub fn unselected_pane_border_opacity(is_dark: bool) -> f32 {
    if is_dark {
        UNSELECTED_PANE_BORDER_OPACITY_DARK
    } else {
        UNSELECTED_PANE_BORDER_OPACITY_LIGHT
    }
}

/// Primary foreground color used for unselected pane borders and stacked-pane
/// dividers.
pub fn unselected_pane_border_rgba(theme: &Theme, is_dark: bool) -> [f32; 4] {
    foreground_rgba_with_opacity(theme, unselected_pane_border_opacity(is_dark))
}

/// Colors shared by shortcut and Helix badge keycaps: primary-foreground key
/// surfaces over a background-colored label so high-opacity faces stay legible.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeycapColors {
    pub lip: [f32; 4],
    pub border: [f32; 4],
    pub face: [f32; 4],
    pub sheen: [f32; 4],
    pub text: [f32; 4],
}

/// Derives keycap colors from the active theme and appearance.
pub fn keycap_colors(is_dark: bool, theme: &Theme) -> KeycapColors {
    let fg = primary_foreground_rgba(theme);
    let bg = ToolbarUniform::color(is_dark, theme);
    KeycapColors {
        lip: rgba_with_opacity(fg, KEYCAP_LIP_OPACITY),
        border: rgba_with_opacity(fg, KEYCAP_BORDER_OPACITY),
        face: rgba_with_opacity(fg, KEYCAP_FACE_OPACITY),
        sheen: rgba_with_opacity(bg, KEYCAP_SHEEN_OPACITY),
        text: [bg[0], bg[1], bg[2], 1.0],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Theme;

    #[test]
    fn hover_color_is_primary_foreground_with_adaptive_opacity() {
        for theme in [Theme::default_dark(), Theme::default_light()] {
            let hover = hover_foreground_rgba(&theme);
            let mut expected = primary_foreground_rgba(&theme);
            expected[3] *= hover_foreground_opacity(&theme);
            assert_eq!(hover, expected);
        }
    }

    #[test]
    fn hover_opacity_doubles_for_dark_or_near_black_primary_text() {
        assert_eq!(
            hover_foreground_opacity(&Theme::default_dark()),
            HOVER_FOREGROUND_OPACITY
        );
        assert_eq!(
            hover_foreground_opacity(&Theme::default_light()),
            HOVER_FOREGROUND_OPACITY_DARK_TEXT
        );

        let mut spec = (*Theme::default_dark()).clone();
        spec.surface.primary.foreground = Color::new(0, 0, 0, 1.0);
        let black = Theme::Owned(Box::new(spec));
        assert_eq!(
            hover_foreground_opacity(&black),
            HOVER_FOREGROUND_OPACITY_DARK_TEXT
        );
    }

    #[test]
    fn mode_badge_opacity_is_higher_for_dark_primary_text() {
        assert_eq!(
            mode_badge_background_opacity(&Theme::default_dark()),
            MODE_BADGE_BACKGROUND_OPACITY
        );
        assert_eq!(
            mode_badge_background_opacity(&Theme::default_light()),
            MODE_BADGE_BACKGROUND_OPACITY_DARK_TEXT
        );
    }

    #[test]
    fn context_menu_background_is_5_percent_lighter_and_border_is_half_foreground() {
        for theme in [Theme::default_dark(), Theme::default_light()] {
            let bg = &theme.surface.primary.background;
            let expected_bg: [f32; 4] = Color {
                red: bg.red + (1.0 - bg.red) * 0.05,
                green: bg.green + (1.0 - bg.green) * 0.05,
                blue: bg.blue + (1.0 - bg.blue) * 0.05,
                alpha: 1.0,
            }
            .into();
            assert_eq!(context_menu_background_rgba(&theme), expected_bg);
            let mut expected_border = primary_foreground_rgba(&theme);
            expected_border[3] *= 0.50;
            assert_eq!(context_menu_border_rgba(&theme), expected_border);
        }
    }

    #[test]
    fn keycap_colors_use_theme_foreground_and_background() {
        for (is_dark, theme) in [
            (true, Theme::default_dark()),
            (false, Theme::default_light()),
        ] {
            let colors = keycap_colors(is_dark, &theme);
            let mut fg = primary_foreground_rgba(&theme);
            fg[3] = 1.0;
            let bg = ToolbarUniform::color(is_dark, &theme);
            assert_eq!(colors.face, rgba_with_opacity(fg, KEYCAP_FACE_OPACITY));
            assert_eq!(colors.border, rgba_with_opacity(fg, KEYCAP_BORDER_OPACITY));
            assert_eq!(colors.lip, rgba_with_opacity(fg, KEYCAP_LIP_OPACITY));
            assert_eq!(colors.sheen, rgba_with_opacity(bg, KEYCAP_SHEEN_OPACITY));
            assert_eq!(colors.text, [bg[0], bg[1], bg[2], 1.0]);
        }
    }
}
