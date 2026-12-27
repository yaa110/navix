use wgpu::{Device, Queue, TextureFormat};

use crate::{
    color::Color,
    gui::{
        Context, Screen,
        render::{EventListener, components::menu::MenuPipeline},
        widgets::MenuCacheKey,
    },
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
        let menu = &mut self.pipeline.bindings.menu;
        let cache_key = menu.cache_key;
        menu.uniform.sync_corner_radii(cache_key);
        let hover = menu.hover_bounds();
        let is_dark = menu.uniform.text_rgba[0] > 0.5;
        if cache_key == MenuCacheKey::CloseConfirm
            && let Some(layout) = menu.close_confirm_layout()
        {
            let cancel_hover = hover == Some(layout.cancel);
            let confirm_hover = hover == Some(layout.confirm);
            let cancel_fill = if is_dark {
                dialog_color(255, 255, 255, if cancel_hover { 0.12 } else { 0.07 })
            } else {
                dialog_color(0, 0, 0, if cancel_hover { 0.09 } else { 0.055 })
            };
            let confirm_fill = if is_dark {
                dialog_color(255, 255, 255, if confirm_hover { 0.48 } else { 0.39 })
            } else {
                dialog_color(0, 0, 0, if confirm_hover { 0.66 } else { 0.78 })
            };
            menu.uniform.secondary_button_bounds = layout.cancel;
            menu.uniform.secondary_button_rgba = cancel_fill;
            menu.uniform.primary_button_bounds = layout.confirm;
            menu.uniform.primary_button_rgba = confirm_fill;
        } else {
            menu.uniform.secondary_button_bounds = [0.0; 4];
            menu.uniform.secondary_button_rgba = [0.0; 4];
            menu.uniform.primary_button_bounds = [0.0; 4];
            menu.uniform.primary_button_rgba = [0.0; 4];
        }
        queue.write_buffer(
            &self.pipeline.buffers.menu,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.menu.uniform]),
        );
    }
}

fn dialog_color(red: u8, green: u8, blue: u8, alpha: f32) -> [f32; 4] {
    Color::new(red, green, blue, alpha).into()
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
