use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::{
    gui::{
        uniforms::{
            ButtonUniform, FLOATING_PANE_RESIZE_ICON_OPACITY, ToolbarUniform, WINDOW_RADIUS,
            foreground_rgba_with_opacity, shadow_rgba,
        },
        widgets::{
            FLOATING_PANE_BORDER_THICKNESS, FLOATING_PANE_CLOSE_MARGIN, FLOATING_PANE_CLOSE_RADIUS,
            FLOATING_PANE_RADIUS, FLOATING_PANE_SHADOW_SOFTNESS, FLOATING_PANE_TOP_BAR_HEIGHT,
        },
    },
    manifest::Theme,
};

/// GPU uniform for the floating pane.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct FloatingPaneUniform {
    pub background_rgba: [f32; 4],
    pub border_rgba: [f32; 4],
    pub shadow_rgba: [f32; 4],
    pub top_bar_rgba: [f32; 4],
    pub top_bar_border_rgba: [f32; 4],
    pub close_rgba: [f32; 4],
    pub close_icon_rgba: [f32; 4],
    pub bounds: [f32; 4],
    pub resize_icon_rgba: [f32; 4],
    _padding: [f32; 2],
    pub window_radius: f32,
    pub is_visible: f32,
    pub close_hovered: f32,
    pub close_pressed: f32,
    pub radius: f32,
    pub border_thickness: f32,
    pub shadow_softness: f32,
    pub top_bar_height: f32,
    pub close_radius: f32,
    pub close_margin: f32,
}

impl FloatingPaneUniform {
    /// Creates a new floating pane uniform.
    pub fn new(is_dark: bool, theme: &Theme) -> Self {
        Self {
            background_rgba: Self::background_color(theme),
            border_rgba: Self::border_color(is_dark, theme),
            shadow_rgba: Self::shadow_color(is_dark, theme),
            top_bar_rgba: ToolbarUniform::color(is_dark, theme),
            top_bar_border_rgba: ToolbarUniform::border_color(theme),
            close_rgba: ButtonUniform::color(is_dark, theme),
            close_icon_rgba: ButtonUniform::icon_color(theme),
            bounds: [0.0; 4],
            resize_icon_rgba: Self::resize_icon_color(theme),
            window_radius: WINDOW_RADIUS,
            is_visible: 0.0,
            close_hovered: 0.0,
            close_pressed: 0.0,
            radius: FLOATING_PANE_RADIUS,
            border_thickness: FLOATING_PANE_BORDER_THICKNESS,
            shadow_softness: FLOATING_PANE_SHADOW_SOFTNESS,
            top_bar_height: FLOATING_PANE_TOP_BAR_HEIGHT,
            close_radius: FLOATING_PANE_CLOSE_RADIUS,
            close_margin: FLOATING_PANE_CLOSE_MARGIN,
            _padding: [0.0; 2],
        }
    }

    /// Updates colors based on theme and appearance.
    pub fn set_colors(&mut self, is_dark: bool, theme: &Theme) {
        self.background_rgba = Self::background_color(theme);
        self.border_rgba = Self::border_color(is_dark, theme);
        self.shadow_rgba = Self::shadow_color(is_dark, theme);
        self.top_bar_rgba = ToolbarUniform::color(is_dark, theme);
        self.top_bar_border_rgba = ToolbarUniform::border_color(theme);
        self.close_rgba = ButtonUniform::color(is_dark, theme);
        self.close_icon_rgba = ButtonUniform::icon_color(theme);
        self.resize_icon_rgba = Self::resize_icon_color(theme);
    }

    fn background_color(theme: &Theme) -> [f32; 4] {
        let mut c: [f32; 4] = (&theme.surface.primary.background).into();
        c[3] = 1.0;
        c
    }

    fn border_color(is_dark: bool, theme: &Theme) -> [f32; 4] {
        foreground_rgba_with_opacity(theme, if is_dark { 0.08 } else { 0.70 })
    }

    fn shadow_color(is_dark: bool, theme: &Theme) -> [f32; 4] {
        #[cfg(target_os = "linux")]
        {
            let _ = (is_dark, theme);
            shadow_rgba(theme, 0.0)
        }
        #[cfg(not(target_os = "linux"))]
        {
            shadow_rgba(theme, if is_dark { 0.5 } else { 0.18 })
        }
    }

    fn resize_icon_color(theme: &Theme) -> [f32; 4] {
        foreground_rgba_with_opacity(theme, FLOATING_PANE_RESIZE_ICON_OPACITY)
    }
}

#[cfg(test)]
mod tests {
    use super::FloatingPaneUniform;
    use crate::{color::Color, gui::uniforms::ToolbarUniform, manifest::Theme};

    fn theme_with_foreground(foreground: Color) -> Theme {
        let mut spec = (*Theme::default_dark()).clone();
        spec.surface.primary.foreground = foreground;
        Theme::Owned(Box::new(spec))
    }

    fn expected_foreground(theme: &Theme) -> [f32; 4] {
        (&theme.surface.primary.foreground).into()
    }

    fn assert_dim_resize_icon(uniform: &FloatingPaneUniform, theme: &Theme) {
        let fg = expected_foreground(theme);
        assert_eq!(uniform.resize_icon_rgba[..3], fg[..3]);
        assert!((uniform.resize_icon_rgba[3] - fg[3] * 0.55).abs() < f32::EPSILON);
    }

    #[test]
    fn floating_pane_shadow_is_disabled_on_linux_only() {
        let uniform = FloatingPaneUniform::new(true, &Theme::default_dark());
        #[cfg(target_os = "linux")]
        assert_eq!(uniform.shadow_rgba[3], 0.0);
        #[cfg(not(target_os = "linux"))]
        assert!(uniform.shadow_rgba[3] > 0.0);
    }

    #[test]
    fn floating_pane_top_bar_matches_tab_bar_and_resize_icon_is_dimmed_foreground() {
        for (is_dark, theme) in [
            (true, Theme::default_dark()),
            (false, Theme::default_light()),
        ] {
            let uniform = FloatingPaneUniform::new(is_dark, &theme);
            assert_eq!(
                uniform.top_bar_rgba,
                ToolbarUniform::color(is_dark, &theme),
                "floating top bar must match the tab bar background"
            );
            assert_dim_resize_icon(&uniform, &theme);
        }
    }

    #[test]
    fn floating_pane_colors_refresh_when_theme_changes() {
        let custom = theme_with_foreground(Color::new(12, 34, 56, 1.0));
        let mut uniform = FloatingPaneUniform::new(true, &Theme::default_dark());
        uniform.set_colors(false, &custom);
        assert_dim_resize_icon(&uniform, &custom);
        assert_eq!(uniform.top_bar_rgba, ToolbarUniform::color(false, &custom));
    }
}
