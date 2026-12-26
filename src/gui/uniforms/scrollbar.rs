use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::{
    color::Color,
    gui::widgets::{SCROLLBAR_HEIGHT, SCROLLBAR_THUMB_RADIUS},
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
    pub fn new(is_dark: bool) -> Self {
        Self {
            rgba: Self::color(is_dark),
            thumb_rgba: Self::thumb_color(is_dark),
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

    /// Updates colors based on appearance.
    pub fn set_color(&mut self, is_dark: bool) {
        self.rgba = Self::color(is_dark);
        self.thumb_rgba = Self::thumb_color(is_dark);
    }

    fn color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(255, 255, 255, 0.02)
        } else {
            Color::new(0, 0, 0, 0.03)
        }
        .into()
    }

    fn thumb_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(255, 255, 255, 0.12)
        } else {
            Color::new(0, 0, 0, 0.16)
        }
        .into()
    }
}
