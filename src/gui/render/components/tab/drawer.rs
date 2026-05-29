use std::ops::Range;

use wgpu::RenderPass;

use crate::gui::render::components::tab::TabPipeline;

/// Interface for drawing terminal tabs.
pub trait TabDrawer<'a> {
    fn draw_tab(&mut self, pipeline: &'a TabPipeline, instances: Range<u32>);
    fn draw_tab_fade(&mut self, pipeline: &'a TabPipeline, instances: Range<u32>);
}

impl<'a> TabDrawer<'a> for RenderPass<'a> {
    /// Draws the specified range of tab instances.
    fn draw_tab(&mut self, pipeline: &'a TabPipeline, instances: Range<u32>) {
        if instances.is_empty() {
            return;
        }

        self.set_pipeline(&pipeline.render_pipeline);
        self.set_bind_group(0, &pipeline.bind_group, &[]);
        self.set_vertex_buffer(0, pipeline.buffers.vertices.slice(..));
        self.draw(0..6, instances);
    }

    /// Draws the tab bar fade-out effect.
    fn draw_tab_fade(&mut self, pipeline: &'a TabPipeline, instances: Range<u32>) {
        if instances.is_empty() {
            return;
        }

        self.set_pipeline(&pipeline.render_pipeline_fade);
        self.set_bind_group(0, &pipeline.bind_group, &[]);
        self.set_vertex_buffer(0, pipeline.buffers.fade_vertices.slice(..));
        self.draw(0..6, instances);
    }
}
