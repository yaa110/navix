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
        let mut secondary_bounds = [0.0; 4];
        let mut secondary_rgba = [0.0; 4];
        let mut primary_bounds = [0.0; 4];
        let mut primary_rgba = [0.0; 4];
        if cache_key == MenuCacheKey::CloseConfirm
            && let Some(layout) = menu.close_confirm_layout()
        {
            let cancel_hover = hover == Some(layout.cancel);
            let confirm_hover = hover == Some(layout.confirm);
            secondary_bounds = layout.cancel;
            secondary_rgba = if is_dark {
                dialog_color(255, 255, 255, if cancel_hover { 0.12 } else { 0.07 })
            } else {
                dialog_color(0, 0, 0, if cancel_hover { 0.09 } else { 0.055 })
            };
            primary_bounds = layout.confirm;
            primary_rgba = if is_dark {
                dialog_color(255, 255, 255, if confirm_hover { 0.48 } else { 0.39 })
            } else {
                dialog_color(0, 0, 0, if confirm_hover { 0.66 } else { 0.78 })
            };
        } else if cache_key == MenuCacheKey::CaptureDialog
            && let Some(layout) = menu.capture_dialog_layout()
        {
            secondary_bounds = layout.pane;
            primary_bounds = layout.tab;
            secondary_rgba = capture_fill(is_dark, hover == Some(layout.pane));
            primary_rgba = capture_fill(is_dark, hover == Some(layout.tab));
        }
        menu.uniform.secondary_button_bounds = secondary_bounds;
        menu.uniform.secondary_button_rgba = secondary_rgba;
        menu.uniform.primary_button_bounds = primary_bounds;
        menu.uniform.primary_button_rgba = primary_rgba;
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

fn capture_fill(is_dark: bool, hovered: bool) -> [f32; 4] {
    if is_dark {
        dialog_color(255, 255, 255, if hovered { 0.14 } else { 0.08 })
    } else {
        dialog_color(0, 0, 0, if hovered { 0.10 } else { 0.06 })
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
