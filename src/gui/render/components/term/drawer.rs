use std::{ops::Range, sync::Arc};

use wgpu::{BindGroup, RenderPass};

use crate::gui::render::components::term::TermPipeline;

/// One ready-to-draw Kitty Graphics image placement in the current frame.
pub struct KittyImageDraw {
    pub bind_group: Arc<BindGroup>,
    pub vertex_index: u32,
    pub is_floating: bool,
}

pub trait TermDrawer<'a> {
    fn draw_term_bg(&mut self, pipeline: &'a TermPipeline, instances: Range<u32>);
    fn draw_term_glyph(&mut self, pipeline: &'a TermPipeline, instances: Range<u32>);
    fn draw_term_cursor(&mut self, pipeline: &'a TermPipeline, instances: Range<u32>);
    fn draw_term_composite(&mut self, pipeline: &'a TermPipeline, instances: Range<u32>);
    fn draw_term_images(
        &mut self,
        pipeline: &'a TermPipeline,
        draws: &'a [KittyImageDraw],
        floating: bool,
    );
}

impl<'a> TermDrawer<'a> for RenderPass<'a> {
    fn draw_term_bg(&mut self, pipeline: &'a TermPipeline, instances: Range<u32>) {
        if instances.is_empty() {
            return;
        }
        self.set_pipeline(&pipeline.bg_pipeline);
        self.set_bind_group(0, &pipeline.screen_bind_group, &[]);
        self.set_vertex_buffer(0, pipeline.buffers.bg.slice(..));
        self.draw(0..6, instances);
    }

    fn draw_term_glyph(&mut self, pipeline: &'a TermPipeline, instances: Range<u32>) {
        if instances.is_empty() {
            return;
        }
        self.set_pipeline(&pipeline.glyph_pipeline);
        self.set_bind_group(0, &pipeline.screen_bind_group, &[]);
        self.set_bind_group(1, &pipeline.atlas_bind_group, &[]);
        self.set_vertex_buffer(0, pipeline.buffers.glyph.slice(..));
        self.draw(0..6, instances);
    }

    fn draw_term_cursor(&mut self, pipeline: &'a TermPipeline, instances: Range<u32>) {
        if instances.is_empty() {
            return;
        }
        self.set_pipeline(&pipeline.bg_pipeline);
        self.set_bind_group(0, &pipeline.screen_bind_group, &[]);
        self.set_vertex_buffer(0, pipeline.buffers.cursor.slice(..));
        self.draw(0..6, instances);
    }

    fn draw_term_composite(&mut self, pipeline: &'a TermPipeline, instances: Range<u32>) {
        if instances.is_empty() {
            return;
        }
        self.set_pipeline(&pipeline.composite_pipeline);
        self.set_bind_group(0, &pipeline.screen_bind_group, &[]);
        self.set_bind_group(1, &pipeline.composite_bind_group, &[]);
        self.set_vertex_buffer(0, pipeline.buffers.composite.slice(..));
        self.draw(0..6, instances);
    }

    fn draw_term_images(
        &mut self,
        pipeline: &'a TermPipeline,
        draws: &'a [KittyImageDraw],
        floating: bool,
    ) {
        if !draws.iter().any(|d| d.is_floating == floating) {
            return;
        }
        self.set_pipeline(&pipeline.image_pipeline);
        self.set_bind_group(0, &pipeline.screen_bind_group, &[]);
        self.set_vertex_buffer(0, pipeline.buffers.image.slice(..));
        for draw in draws.iter().filter(|d| d.is_floating == floating) {
            self.set_bind_group(1, draw.bind_group.as_ref(), &[]);
            self.draw(0..6, draw.vertex_index..draw.vertex_index + 1);
        }
    }
}
