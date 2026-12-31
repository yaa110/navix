use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::{
    gui::{
        uniforms::{foreground_rgba_with_opacity, has_dark_primary_text},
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
    pub fn new(theme: &Theme) -> Self {
        Self {
            rgba: Self::color(theme),
            thumb_rgba: Self::thumb_color(theme),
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
    pub fn set_color(&mut self, theme: &Theme) {
        self.rgba = Self::color(theme);
        self.thumb_rgba = Self::thumb_color(theme);
    }

    fn color(theme: &Theme) -> [f32; 4] {
        foreground_rgba_with_opacity(
            theme,
            if has_dark_primary_text(theme) {
                0.03
            } else {
                0.02
            },
        )
    }

    fn thumb_color(theme: &Theme) -> [f32; 4] {
        foreground_rgba_with_opacity(
            theme,
            if has_dark_primary_text(theme) {
                0.16
            } else {
                0.12
            },
        )
    }
}
