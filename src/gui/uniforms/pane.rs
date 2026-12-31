use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::{
    gui::{
        uniforms::{primary_foreground_rgba, unselected_pane_border_rgba},
        widgets::{PANE_BORDER_RADIUS, PANE_BORDER_THICKNESS, PANE_OUTER_GAP},
    },
    manifest::{Config, PaneBorderStyle, Theme, Tint},
};

/// GPU uniform for terminal panes.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct PaneUniform {
    pub border_rgba: [f32; 4],
    pub focused_rgba: [f32; 4],
    pub broadcast_rgba: [f32; 4],
    pub focused_rect: [f32; 4],
    pub _padding: [f32; 3],
    pub border_style: f32,
    pub border_radius: f32,
    pub outer_gap: f32,
    pub inner_padding: f32,
    pub border_thickness: f32,
}

impl PaneUniform {
    /// Creates a new pane uniform.
    pub fn new(conf: &Config, theme: &Theme) -> Self {
        Self {
            border_rgba: Self::border_color(theme),
            focused_rgba: conf.pane.focused_color.to_color(theme).into(),
            broadcast_rgba: Self::foreground_color(theme),
            focused_rect: [0.0; 4],
            border_style: conf.pane.border.as_f32(),
            border_radius: PANE_BORDER_RADIUS,
            outer_gap: PANE_OUTER_GAP,
            inner_padding: conf.pane.padding,
            border_thickness: PANE_BORDER_THICKNESS,
            _padding: [0.0; 3],
        }
    }

    /// Updates colors based on theme and focus state.
    pub fn set_color(&mut self, theme: &Theme, focused_color: &Tint) {
        self.border_rgba = Self::border_color(theme);
        self.focused_rgba = focused_color.to_color(theme).into();
        self.broadcast_rgba = Self::foreground_color(theme);
    }

    /// Updates the border style.
    pub fn set_border_style(&mut self, style: PaneBorderStyle) {
        self.border_style = style.as_f32();
    }

    fn border_color(theme: &Theme) -> [f32; 4] {
        unselected_pane_border_rgba(theme)
    }

    fn foreground_color(theme: &Theme) -> [f32; 4] {
        primary_foreground_rgba(theme)
    }
}

#[cfg(test)]
mod tests {
    use super::PaneUniform;
    use crate::{
        color::Color,
        manifest::{Config, Theme, Tint},
    };

    fn theme_with_foreground(foreground: Color) -> Theme {
        let mut spec = (*Theme::default_dark()).clone();
        spec.surface.primary.foreground = foreground;
        Theme::Owned(Box::new(spec))
    }

    fn expected_foreground(theme: &Theme) -> [f32; 4] {
        (&theme.surface.primary.foreground).into()
    }

    #[test]
    fn pane_border_and_broadcast_colors_follow_theme_foreground() {
        for theme in [Theme::default_dark(), Theme::default_light()] {
            let uniform = PaneUniform::new(&Config::default(), &theme);
            let fg = expected_foreground(&theme);
            assert_eq!(uniform.focused_rgba, fg);
            assert_eq!(uniform.broadcast_rgba, fg);
            let opacity = crate::gui::uniforms::unselected_pane_border_opacity(&theme);
            assert_eq!(uniform.border_rgba[..3], fg[..3]);
            assert!((uniform.border_rgba[3] - fg[3] * opacity).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn pane_colors_refresh_when_theme_changes() {
        let custom = theme_with_foreground(Color::new(12, 34, 56, 1.0));
        let mut uniform = PaneUniform::new(&Config::default(), &Theme::default_dark());
        let fg = expected_foreground(&custom);
        uniform.set_color(&custom, &Tint::Foreground);
        assert_eq!(uniform.focused_rgba, fg);
        assert_eq!(uniform.broadcast_rgba, fg);
        assert_eq!(uniform.border_rgba[..3], fg[..3]);
        let opacity = crate::gui::uniforms::unselected_pane_border_opacity(&custom);
        assert!((uniform.border_rgba[3] - opacity).abs() < f32::EPSILON);
    }

    #[test]
    fn stacked_dividers_use_half_opacity_foreground_border_without_extra_fade() {
        let shader = include_str!("../shaders/pane.wgsl");
        let stack = shader
            .split("let stack_color")
            .nth(1)
            .and_then(|section| section.split(';').next())
            .expect("stack_color declaration");
        assert!(stack.contains("pane.border_rgba"));
        assert!(!stack.contains("0.52"));
    }
}
