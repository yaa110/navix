use crate::gui::floating_pane::{FloatingPanePipeline, FloatingPaneText};
use crate::gui::{Context, Screen};
use crate::manifest::Theme;
use wgpu::{Device, Queue, TextureFormat};

pub struct FloatingPaneRenderer {
    pub pipeline: FloatingPanePipeline,
    pub text: FloatingPaneText,
}

impl FloatingPaneRenderer {
    pub fn new(ctx: &Context, device: &Device, format: TextureFormat) -> Self {
        Self {
            pipeline: FloatingPanePipeline::new(ctx, device, format),
            text: FloatingPaneText::new(device),
        }
    }

    pub fn update_screen(&mut self, queue: &Queue, screen: &Screen) {
        self.pipeline.update_screen(queue, screen);
    }

    pub fn update_appearance(&mut self, queue: &Queue, is_dark: bool, theme: &Theme) {
        self.pipeline.bindings.update_appearance(is_dark, theme);
        self.update_floating_pane(queue);
    }

    pub fn update_floating_pane(&mut self, queue: &Queue) {
        queue.write_buffer(
            &self.pipeline.buffers.floating_pane,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.floating_pane.uniform]),
        );
    }
}
