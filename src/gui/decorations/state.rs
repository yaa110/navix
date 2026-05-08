use crate::color::Color;
use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct StateUniform {
    pub background_rgba: [f32; 4],
    pub mouse_position: [f32; 2],
    pub scale_factor: f32,
    pub left_is_pressed: f32,
}

impl StateUniform {
    pub fn new(color: &Color, scale_factor: f32) -> Self {
        Self {
            background_rgba: [color.red, color.green, color.blue, color.alpha],
            scale_factor,
            mouse_position: [0.0; 2],
            left_is_pressed: 0.0,
        }
    }

    pub fn set_color(&mut self, color: &Color) {
        self.background_rgba = [color.red, color.green, color.blue, color.alpha];
    }
}
