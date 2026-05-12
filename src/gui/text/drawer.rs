use crate::gui::text::TextPipeline;
use wgpu::{Buffer, RenderPass};

pub trait TextDrawer<'a> {
    fn draw_text(
        &mut self,
        pipeline: &'a TextPipeline,
        vertex_buffer: &'a Buffer,
        num_vertices: u32,
    );
}

impl<'a> TextDrawer<'a> for RenderPass<'a> {
    fn draw_text(
        &mut self,
        pipeline: &'a TextPipeline,
        vertex_buffer: &'a Buffer,
        num_vertices: u32,
    ) {
        self.set_pipeline(&pipeline.render_pipeline);
        self.set_bind_group(0, &pipeline.screen_bind_group, &[]);
        self.set_bind_group(1, &pipeline.atlas_bind_group, &[]);
        self.set_vertex_buffer(0, vertex_buffer.slice(..));
        self.draw(0..num_vertices, 0..1);
    }
}
