use crate::{
    gui::{Context, pane::PanePipeline},
    manifest::{Theme, Tint},
};
use wgpu::{Device, Queue, TextureFormat};

pub struct PaneRenderer {
    pub pipeline: PanePipeline,
}

impl PaneRenderer {
    pub fn new(ctx: &Context, device: &Device, format: TextureFormat) -> Self {
        Self {
            pipeline: PanePipeline::new(ctx, device, format),
        }
    }

    pub fn update_appearance(&mut self, queue: &Queue, theme: &Theme, focused_color: &Tint) {
        self.pipeline
            .bindings
            .update_appearance(theme, focused_color);
        self.update_pane(queue);
    }

    pub fn update_pane(&mut self, queue: &Queue) {
        queue.write_buffer(
            &self.pipeline.buffers.pane,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.uniform]),
        );
    }
}
