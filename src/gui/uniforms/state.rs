use crate::{color::Color, gui::Screen};
use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct StateUniform {
    pub background_rgba: [f32; 4],
    pub mouse_position: [f32; 2],
    pub resolution: [f32; 2],
    pub window_radius: f32,
    pub scale_factor: f32,
    pub left_is_pressed: f32,
    pub show_buttons: f32,
    pub _padding: [f32; 3],
    pub show_decorations: f32,
}

impl StateUniform {
    pub fn new(color: &Color, screen: &Screen, show_buttons: bool, show_decorations: bool) -> Self {
        Self {
            background_rgba: [color.red, color.green, color.blue, color.alpha],
            mouse_position: [0.0; 2],
            resolution: [screen.width as _, screen.height as _],
            window_radius: 20.0,
            scale_factor: screen.scale_factor,
            left_is_pressed: 0.0,
            show_buttons: if show_buttons { 1.0 } else { 0.0 },
            show_decorations: if show_decorations { 1.0 } else { 0.0 },
            _padding: [0.0; 3],
        }
    }

    pub fn set_visiblity(&mut self, buttons: bool, decorations: bool) {
        self.show_buttons = if buttons { 1.0 } else { 0.0 };
        self.show_decorations = if decorations { 1.0 } else { 0.0 };
    }

    pub fn set_color(&mut self, color: &Color) {
        self.background_rgba = [color.red, color.green, color.blue, color.alpha];
    }

    pub fn update_screen(&mut self, screen: &Screen) {
        self.resolution = [screen.width as _, screen.height as _];
        self.scale_factor = screen.scale_factor;
    }
}
