use std::ops::Range;

use wgpu::{Buffer, RenderPass};

use crate::gui::text::TextPipeline;

/// Interface for drawing text.
pub trait TextDrawer<'a> {
    fn draw_text(
        &mut self,
        pipeline: &'a TextPipeline,
        vertex_buffer: &'a Buffer,
        vertices: Range<u32>,
    );
}

impl<'a> TextDrawer<'a> for RenderPass<'a> {
    /// Draws the specified range of text vertices using the provided buffer.
    fn draw_text(
        &mut self,
        pipeline: &'a TextPipeline,
        vertex_buffer: &'a Buffer,
        vertices: Range<u32>,
    ) {
        if vertices.is_empty() {
            return;
        }
        self.set_pipeline(&pipeline.render_pipeline);
        self.set_bind_group(0, &pipeline.screen_bind_group, &[]);
        self.set_bind_group(1, &pipeline.atlas_bind_group, &[]);
        self.set_vertex_buffer(0, vertex_buffer.slice(..));
        self.draw(vertices, 0..1);
    }
}
