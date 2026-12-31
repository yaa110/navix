use wgpu::Device;

use crate::gui::{
    Screen,
    render::components::{helix_text::HelixText, menu::MenuText, pane::PaneText, tab::TabText},
    uniforms::ScreenUniform,
};

/// CPU-side state for text rendering across components.
pub struct TextBindings {
    pub screen: ScreenUniform,
    pub menu: MenuText,
    pub tab: TabText,
    pub pane: PaneText,
    pub helix: HelixText,
}

impl TextBindings {
    /// Creates new text bindings.
    pub fn new(device: &Device, scale_factor: f32) -> Self {
        Self {
            screen: ScreenUniform::new(scale_factor),
            menu: MenuText::new(device, scale_factor),
            tab: TabText::new(device, scale_factor),
            pane: PaneText::new(device, scale_factor),
            helix: HelixText::new(device, scale_factor),
        }
    }

    /// Updates screen dimensions and invalidates text caches.
    pub fn update_screen(&mut self, screen: &Screen) {
        self.menu.invalidate_cache(screen.scale_factor);
        self.tab.invalidate_cache(screen.scale_factor);
        self.pane.invalidate_cache(screen.scale_factor);
        self.helix.invalidate_cache(screen.scale_factor);
        self.screen.update(screen);
    }
}
