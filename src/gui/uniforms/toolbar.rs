use crate::{
    color::Color,
    gui::uniforms::{BUTTON_MARGIN, BUTTON_RADIUS},
};
use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

pub const TOOLBAR_HEIGHT: f32 = (BUTTON_MARGIN + BUTTON_RADIUS) * 2.0;
pub const TOOLBAR_BORDER_THICKNESS: f32 = 1.0;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct ToolbarUniform {
    rgba: [f32; 4],
    border_rgba: [f32; 4],
    pub height: f32,
    border_thickness: f32,
    _padding: [f32; 2],
}

impl ToolbarUniform {
    pub fn new(is_dark: bool) -> Self {
        Self {
            rgba: Self::color(is_dark),
            border_rgba: Self::border_color(is_dark),
            height: TOOLBAR_HEIGHT,
            border_thickness: TOOLBAR_BORDER_THICKNESS,
            _padding: [0.0; 2],
        }
    }

    pub fn hit_test(&self, scale_factor: f32, mouse_y: f32) -> bool {
        mouse_y > 0.0 && mouse_y <= self.height * scale_factor
    }

    pub fn set_color(&mut self, is_dark: bool) {
        self.rgba = Self::color(is_dark);
        self.border_rgba = Self::border_color(is_dark);
    }

    pub fn border_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(20, 20, 20, 1.0)
        } else {
            Color::new(255, 255, 255, 1.0)
        }
        .into()
    }

    pub fn color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(30, 30, 30, 1.0)
        } else {
            Color::new(245, 245, 245, 1.0)
        }
        .into()
    }
}
