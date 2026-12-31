use wgpu::{Device, Queue, TextureFormat};

use crate::{
    gui::{
        Context, Screen,
        render::{EventListener, components::floating_pane::FloatingPanePipeline},
        widgets::PaneState,
    },
    manifest::Theme,
};

/// Specialized renderer for the floating pane component.
pub struct FloatingPaneRenderer {
    pub pipeline: FloatingPanePipeline,
}

impl FloatingPaneRenderer {
    /// Creates a new floating pane renderer.
    pub fn new(ctx: &Context, device: &Device, format: TextureFormat) -> Self {
        Self {
            pipeline: FloatingPanePipeline::new(ctx, device, format),
        }
    }

    /// Updates screen dimensions and re-syncs the pipeline buffer.
    pub fn update_screen(&mut self, queue: &Queue, screen: &Screen) {
        self.pipeline.update_screen(queue, screen);
    }

    /// Updates theme-derived properties (colors) and re-syncs the buffer.
    pub fn update_theme(&mut self, queue: &Queue, theme: &Theme) {
        self.pipeline.bindings.update_theme(theme);
        self.update_buffer(queue);
    }

    /// Synchronizes the floating pane uniform buffer with the CPU state.
    pub fn update_buffer(&mut self, queue: &Queue) {
        queue.write_buffer(
            &self.pipeline.buffers.floating_pane,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.floating_pane.uniform]),
        );
    }
}

impl EventListener for FloatingPaneRenderer {
    fn on_config(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        let theme = ctx.active_theme();
        self.update_theme(queue, theme);
    }

    fn on_theme(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        let theme = ctx.active_theme();
        self.update_theme(queue, theme);
    }

    fn on_screen(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        self.update_screen(queue, &ctx.screen);

        let decorations = ctx.config.window.decorations_state();
        let fp = &mut self.pipeline.bindings.floating_pane;
        fp.clamp_to_screen(
            ctx.screen.logical_width(),
            ctx.screen.logical_height(),
            PaneState::top(
                decorations.toolbar,
                decorations.custom_buttons,
                ctx.config.tab.position,
            ),
        );
        fp.sync_uniform();

        self.update_buffer(queue);
    }
}
