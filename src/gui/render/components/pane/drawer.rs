use std::ops::Range;

use wgpu::RenderPass;

use crate::gui::render::components::pane::PanePipeline;

/// Interface for drawing terminal panes.
pub trait PaneDrawer<'a> {
    fn draw_pane(&mut self, pipeline: &'a PanePipeline, instances: Range<u32>);
}

impl<'a> PaneDrawer<'a> for RenderPass<'a> {
    /// Draws the specified range of pane instances.
    fn draw_pane(&mut self, pipeline: &'a PanePipeline, instances: Range<u32>) {
        if instances.is_empty() {
            return;
        }

        self.set_pipeline(&pipeline.render_pipeline);
        self.set_bind_group(0, &pipeline.bind_group, &[]);
        self.set_vertex_buffer(0, pipeline.buffers.vertices.slice(..));
        self.draw(0..6, instances);
    }
}
