use wgpu::{Device, Queue, TextureFormat};

use crate::{
    gui::{
        Context, Screen,
        render::{EventListener, components::menu::MenuPipeline},
        widgets::MenuCacheKey,
    },
    manifest::Theme,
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
    pub fn update_appearance(&mut self, queue: &Queue, is_dark: bool, theme: &Theme) {
        self.pipeline.bindings.update_appearance(is_dark, theme);
        self.update_menu(queue);
    }

    /// Synchronizes the menu uniform buffer with the CPU state.
    pub fn update_menu(&mut self, queue: &Queue) {
        let menu = &mut self.pipeline.bindings.menu;
        let cache_key = menu.cache_key;
        menu.uniform
            .set_background_rgba(menu.background_rgba_for(cache_key));
        menu.uniform.border_rgba = menu.border_rgba_for(cache_key);
        menu.uniform.sync_corner_radii(cache_key);
        let hover = menu.hover_bounds();
        let text_rgba = menu.uniform.text_rgba;
        let mut secondary_bounds = [0.0; 4];
        let mut secondary_rgba = [0.0; 4];
        let mut primary_bounds = [0.0; 4];
        let mut primary_rgba = [0.0; 4];
        if cache_key == MenuCacheKey::CloseConfirm
            && let Some(layout) = menu.close_confirm_layout()
        {
            let hover_alpha = menu.uniform.hover_rgba[3];
            secondary_bounds = layout.cancel;
            secondary_rgba =
                dialog_button_fill(text_rgba, hover == Some(layout.cancel), false, hover_alpha);
            primary_bounds = layout.confirm;
            primary_rgba =
                dialog_button_fill(text_rgba, hover == Some(layout.confirm), true, hover_alpha);
        } else if cache_key == MenuCacheKey::CaptureDialog
            && let Some(layout) = menu.capture_dialog_layout()
        {
            let hover_alpha = menu.uniform.hover_rgba[3];
            secondary_bounds = layout.pane;
            primary_bounds = layout.tab;
            secondary_rgba =
                dialog_button_fill(text_rgba, hover == Some(layout.pane), false, hover_alpha);
            primary_rgba =
                dialog_button_fill(text_rgba, hover == Some(layout.tab), false, hover_alpha);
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

fn dialog_button_fill(
    mut text_rgba: [f32; 4],
    hovered: bool,
    emphasized: bool,
    hover_alpha: f32,
) -> [f32; 4] {
    text_rgba[3] = if hovered {
        hover_alpha
    } else if emphasized {
        0.03
    } else {
        0.015
    };
    text_rgba
}

impl EventListener for MenuRenderer {
    fn on_config(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        self.update_screen(queue, &ctx.screen);
        let theme = ctx.config.theme(ctx.is_dark);
        self.update_appearance(queue, ctx.is_dark, theme);
        self.update_menu(queue);
    }

    fn on_appearance(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        let theme = ctx.config.theme(ctx.is_dark);
        self.update_appearance(queue, ctx.is_dark, theme);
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
