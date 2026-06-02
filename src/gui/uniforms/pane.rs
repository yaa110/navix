use bytemuck::{Pod, Zeroable};
use zepix_macros::Std140;

use crate::{
    gui::widgets::{PANE_BORDER_RADIUS, PANE_BORDER_THICKNESS, PANE_INNER_PADDING, PANE_OUTER_GAP},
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
    pub fn new(conf: &Config, is_dark: bool) -> Self {
        let theme = conf.theme(is_dark);
        Self {
            border_rgba: Self::border_color(theme, is_dark),
            focused_rgba: conf.pane.focused_color.to_color(theme).into(),
            broadcast_rgba: Self::foreground_color(theme),
            focused_rect: [0.0; 4],
            border_style: conf.pane.border.as_f32(),
            border_radius: PANE_BORDER_RADIUS,
            outer_gap: PANE_OUTER_GAP,
            inner_padding: PANE_INNER_PADDING,
            border_thickness: PANE_BORDER_THICKNESS,
            _padding: [0.0; 3],
        }
    }

    /// Updates colors based on theme and focus state.
    pub fn set_color(&mut self, theme: &Theme, focused_color: &Tint, is_dark: bool) {
        self.border_rgba = Self::border_color(theme, is_dark);
        self.focused_rgba = focused_color.to_color(theme).into();
        self.broadcast_rgba = Self::foreground_color(theme);
    }

    /// Updates the border style.
    pub fn set_border_style(&mut self, style: PaneBorderStyle) {
        self.border_style = style.as_f32();
    }

    fn border_color(theme: &Theme, is_dark: bool) -> [f32; 4] {
        let mut color = theme.surface.primary.foreground.clone();
        color.alpha = if is_dark { 0.35 } else { 0.7 };
        color.into()
    }

    fn foreground_color(theme: &Theme) -> [f32; 4] {
        theme.surface.primary.foreground.clone().into()
    }
}
