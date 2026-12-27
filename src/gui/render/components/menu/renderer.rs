use wgpu::{Device, Queue, TextureFormat};

use crate::gui::{
    Context, Screen,
    render::{EventListener, components::menu::MenuPipeline},
};

/// Specialized renderer for UI menus.
pub struct MenuRenderer {
    pub pipeline: MenuPipeline,
}

impl MenuRenderer {
    /// Creates a new menu renderer.
    pub fn new(ctx: &Context, device: &Device, format: TextureFormat) -> Self {
        Self {
            pipeline: MenuPipeline::new(ctx, device, format),
        }
    }

    /// Updates screen dimensions and re-syncs the buffer.
    pub fn update_screen(&mut self, queue: &Queue, screen: &Screen) {
        self.pipeline.bindings.update_screen(screen);
        queue.write_buffer(
            &self.pipeline.buffers.screen,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.screen]),
        );
    }

    /// Updates appearance-specific properties (colors) and re-syncs the buffer.
    pub fn update_appearance(&mut self, queue: &Queue, is_dark: bool) {
        self.pipeline.bindings.update_appearance(is_dark);
        self.update_menu(queue);
    }

    /// Synchronizes the menu uniform buffer with the CPU state.
    pub fn update_menu(&mut self, queue: &Queue) {
        let cache_key = self.pipeline.bindings.menu.cache_key;
        self.pipeline
            .bindings
            .menu
            .uniform
            .sync_corner_radii(cache_key);
        queue.write_buffer(
            &self.pipeline.buffers.menu,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.menu.uniform]),
        );
    }
}

impl EventListener for MenuRenderer {
    fn on_config(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        self.update_screen(queue, &ctx.screen);
        self.update_appearance(queue, ctx.is_dark);
        self.update_menu(queue);
    }

    fn on_appearance(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        self.update_appearance(queue, ctx.is_dark);
    }

    fn on_screen(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        self.update_screen(queue, &ctx.screen);
    }

    fn on_escape(&mut self, _ctx: &Context, _device: &Device, _queue: &Queue) -> bool {
        let menu = &mut self.pipeline.bindings.menu;
        if menu.is_visible {
            menu.hide();
            return true;
        }
        false
    }
}
