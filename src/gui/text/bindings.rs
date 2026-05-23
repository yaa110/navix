use crate::gui::{
    Screen,
    text::{MenuLabelVertex, PaneTitleVertex, TabTitleVertex},
    uniforms::ScreenUniform,
};
use wgpu::Device;

pub struct TextBindings {
    pub screen: ScreenUniform,
    pub menu: MenuLabelVertex,
    pub tab: TabTitleVertex,
    pub pane: PaneTitleVertex,
}

impl TextBindings {
    pub fn new(device: &Device, scale_factor: f32) -> Self {
        Self {
            screen: ScreenUniform::new(scale_factor),
            menu: MenuLabelVertex::new(device, scale_factor),
            tab: TabTitleVertex::new(device, scale_factor),
            pane: PaneTitleVertex::new(device, scale_factor),
        }
    }

    pub fn update_screen(&mut self, screen: &Screen) {
        self.menu.invalidate_cache(screen.scale_factor);
        self.tab.invalidate_cache(screen.scale_factor);
        self.pane.invalidate_cache(screen.scale_factor);
        self.screen.resolution = [screen.width as f32, screen.height as f32];
        self.screen.scale_factor = screen.scale_factor;
    }
}
