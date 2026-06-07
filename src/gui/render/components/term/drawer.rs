use std::ops::Range;

use wgpu::RenderPass;

use crate::gui::render::components::term::TermPipeline;

pub trait TermDrawer<'a> {
    fn draw_terminal_bg(&mut self, pipeline: &'a TermPipeline, instances: Range<u32>);
    fn draw_terminal_glyph(&mut self, pipeline: &'a TermPipeline, instances: Range<u32>);
    fn draw_terminal_composite(&mut self, pipeline: &'a TermPipeline, instances: Range<u32>);
}

impl<'a> TermDrawer<'a> for RenderPass<'a> {
    fn draw_terminal_bg(&mut self, pipeline: &'a TermPipeline, instances: Range<u32>) {
        if instances.is_empty() {
            return;
        }
        self.set_pipeline(&pipeline.bg_pipeline);
        self.set_bind_group(0, &pipeline.screen_bind_group, &[]);
        self.set_vertex_buffer(0, pipeline.buffers.bg.slice(..));
        self.draw(0..6, instances);
    }

    fn draw_terminal_glyph(&mut self, pipeline: &'a TermPipeline, instances: Range<u32>) {
        if instances.is_empty() {
            return;
        }
        self.set_pipeline(&pipeline.glyph_pipeline);
        self.set_bind_group(0, &pipeline.screen_bind_group, &[]);
        self.set_bind_group(1, &pipeline.atlas_bind_group, &[]);
        self.set_vertex_buffer(0, pipeline.buffers.glyph.slice(..));
        self.draw(0..6, instances);
    }

    fn draw_terminal_composite(&mut self, pipeline: &'a TermPipeline, instances: Range<u32>) {
        if instances.is_empty() || pipeline.composite_bind_group.is_none() {
            return;
        }
        self.set_pipeline(&pipeline.composite_pipeline);
        self.set_bind_group(0, &pipeline.screen_bind_group, &[]);
        self.set_bind_group(
            1,
            unsafe { pipeline.composite_bind_group.as_ref().unwrap_unchecked() },
            &[],
        );
        self.set_vertex_buffer(0, pipeline.buffers.composite.slice(..));
        self.draw(0..6, instances);
    }
}
