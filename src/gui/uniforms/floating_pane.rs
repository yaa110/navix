use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::{
    color::Color,
    gui::{
        uniforms::{ButtonUniform, ToolbarUniform, WINDOW_RADIUS},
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
            border_rgba: Self::border_color(is_dark),
            shadow_rgba: Self::shadow_color(is_dark),
            top_bar_rgba: ToolbarUniform::color(is_dark, theme),
            top_bar_border_rgba: ToolbarUniform::border_color(is_dark),
            close_rgba: ButtonUniform::color(is_dark),
            bounds: [0.0; 4],
            resize_icon_rgba: Self::resize_icon_default(is_dark),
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
        self.border_rgba = Self::border_color(is_dark);
        self.shadow_rgba = Self::shadow_color(is_dark);
        self.top_bar_rgba = ToolbarUniform::color(is_dark, theme);
        self.top_bar_border_rgba = ToolbarUniform::border_color(is_dark);
        self.close_rgba = ButtonUniform::color(is_dark);
        self.resize_icon_rgba = Self::resize_icon_color(is_dark, theme);
    }

    fn background_color(theme: &Theme) -> [f32; 4] {
        let mut c: [f32; 4] = (&theme.surface.primary.background).into();
        c[3] = 1.0;
        c
    }

    fn border_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(255, 255, 255, 0.08)
        } else {
            Color::new(0, 0, 0, 0.7)
        }
        .into()
    }

    fn shadow_color(is_dark: bool) -> [f32; 4] {
        #[cfg(target_os = "linux")]
        {
            let _ = is_dark;
            Color::new(0, 0, 0, 0.0).into()
        }
        #[cfg(not(target_os = "linux"))]
        {
            if is_dark {
                Color::new(0, 0, 0, 0.5)
            } else {
                Color::new(0, 0, 0, 0.18)
            }
            .into()
        }
    }

    fn resize_icon_default(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(255, 255, 255, 0.14)
        } else {
            Color::new(0, 0, 0, 0.7)
        }
        .into()
    }

    fn resize_icon_color(is_dark: bool, theme: &Theme) -> [f32; 4] {
        let alpha = if is_dark { 0.14 } else { 0.7 };
        let mut c = theme.surface.primary.foreground.clone();
        c.alpha = alpha;
        c.into()
    }
}

#[cfg(test)]
mod tests {
    use super::FloatingPaneUniform;
    use crate::manifest::Theme;

    #[test]
    fn floating_pane_shadow_is_disabled_on_linux_only() {
        let uniform = FloatingPaneUniform::new(true, &Theme::default_dark());
        #[cfg(target_os = "linux")]
        assert_eq!(uniform.shadow_rgba[3], 0.0);
        #[cfg(not(target_os = "linux"))]
        assert!(uniform.shadow_rgba[3] > 0.0);
    }
}
