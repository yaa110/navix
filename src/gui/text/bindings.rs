use crate::gui::{Screen, text::MenuVertex, uniforms::ScreenUniform};
use wgpu::Device;

pub struct TextBindings {
    pub screen: ScreenUniform,
    pub menu: MenuVertex,
}

impl TextBindings {
    pub fn new(device: &Device, scale_factor: f32) -> Self {
        Self {
            screen: ScreenUniform::new(),
            menu: MenuVertex::new(device, scale_factor),
        }
    }

    pub fn update_screen(&mut self, screen: &Screen) {
        self.menu.invalidate_cache(screen.scale_factor);
        self.screen.resolution = [screen.width as f32, screen.height as f32];
    }
}
