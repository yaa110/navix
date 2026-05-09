use crate::{
    color::Color,
    gui::decorations::{BUTTON_MARGIN, BUTTON_RADIUS},
};
use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct ToolbarUniform {
    pub rgba: [f32; 4],
    pub border_rgba: [f32; 4],
    pub height: f32,
    pub border_thickness: f32,
    pub _padding: [f32; 2],
}

impl ToolbarUniform {
    pub fn new(is_dark: bool) -> Self {
        let color = Self::color(is_dark);
        let border_color = Self::border_color(is_dark);
        Self {
            rgba: [color.red, color.green, color.blue, color.alpha],
            border_rgba: [
                border_color.red,
                border_color.green,
                border_color.blue,
                border_color.alpha,
            ],
            height: (BUTTON_MARGIN + BUTTON_RADIUS) * 2.0,
            border_thickness: 1.0,
            _padding: [0.0; 2],
        }
    }

    pub fn hit_test(&self, scale_factor: f32, mouse_y: f32) -> bool {
        mouse_y > 0.0 && mouse_y <= self.height * scale_factor
    }

    pub fn set_color(&mut self, is_dark: bool) {
        let color = Self::color(is_dark);
        let border_color = Self::border_color(is_dark);
        self.rgba = [color.red, color.green, color.blue, color.alpha];
        self.border_rgba = [
            border_color.red,
            border_color.green,
            border_color.blue,
            border_color.alpha,
        ];
    }

    fn color(is_dark: bool) -> Color {
        if is_dark {
            Color::new(30, 30, 30, 1.0)
        } else {
            Color::new(245, 245, 245, 1.0)
        }
    }

    fn border_color(is_dark: bool) -> Color {
        if is_dark {
            Color::new(20, 20, 20, 1.0)
        } else {
            Color::new(255, 255, 255, 1.0)
        }
    }
}
