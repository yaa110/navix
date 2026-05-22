use crate::gui::pane::PanePipeline;
use wgpu::RenderPass;

pub trait PaneDrawer<'a> {
    fn draw_pane(&mut self, pipeline: &'a PanePipeline);
}

impl<'a> PaneDrawer<'a> for RenderPass<'a> {
    fn draw_pane(&mut self, pipeline: &'a PanePipeline) {
        // TODO self.set_pipeline
        // TODO self.set_bind_group
        // TODO self.draw
    }
}
