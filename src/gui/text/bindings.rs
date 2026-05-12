use crate::gui::{Screen, text::MenuVertex, uniforms::ScreenUniform};
use wgpu::Device;

pub struct TextBindings {
    pub screen: ScreenUniform,
    pub menu: MenuVertex,
}

impl TextBindings {
    pub fn new(device: &Device) -> Self {
        Self {
            screen: ScreenUniform::new(),
            menu: MenuVertex::new(device),
        }
    }

    pub fn update_resolution(&mut self, screen: &Screen) {
        self.screen.resolution = [screen.width as f32, screen.height as f32];
    }
}
