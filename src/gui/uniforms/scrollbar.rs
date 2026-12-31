use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::{
    gui::{
        uniforms::foreground_rgba_with_opacity,
        widgets::{SCROLLBAR_HEIGHT, SCROLLBAR_THUMB_RADIUS},
    },
    manifest::Theme,
};

/// GPU uniform for scrollbars.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct ScrollbarUniform {
    rgba: [f32; 4],
    thumb_rgba: [f32; 4],
    pub thumb_x: f32,
    pub thumb_width: f32,
    pub track_x: f32,
    pub track_width: f32,
    pub height: f32,
    pub thumb_radius: f32,
    pub is_visible: f32,
    /// `0.0` = horizontal (top bar), `1.0` = vertical (left sidebar).
    pub is_vertical: f32,
}

impl ScrollbarUniform {
    /// Creates a new scrollbar uniform.
    pub fn new(is_dark: bool, theme: &Theme) -> Self {
        Self {
            rgba: Self::color(is_dark, theme),
            thumb_rgba: Self::thumb_color(is_dark, theme),
            thumb_x: 0.0,
            thumb_width: 0.0,
            track_x: 0.0,
            track_width: 0.0,
            height: SCROLLBAR_HEIGHT,
            thumb_radius: SCROLLBAR_THUMB_RADIUS,
            is_visible: 0.0,
            is_vertical: 0.0,
        }
    }

    /// Updates colors based on the active theme.
    pub fn set_color(&mut self, is_dark: bool, theme: &Theme) {
        self.rgba = Self::color(is_dark, theme);
        self.thumb_rgba = Self::thumb_color(is_dark, theme);
    }

    fn color(is_dark: bool, theme: &Theme) -> [f32; 4] {
        foreground_rgba_with_opacity(theme, if is_dark { 0.02 } else { 0.03 })
    }

    fn thumb_color(is_dark: bool, theme: &Theme) -> [f32; 4] {
        foreground_rgba_with_opacity(theme, if is_dark { 0.12 } else { 0.16 })
    }
}
