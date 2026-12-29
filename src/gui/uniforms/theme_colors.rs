use crate::{color::Color, manifest::Theme};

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

/// Primary foreground color of the active theme, converted for GPU use.
pub fn primary_foreground_rgba(theme: &Theme) -> [f32; 4] {
    (&theme.surface.primary.foreground).into()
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
