use wgpu::RenderPass;

use crate::gui::render::components::floating_pane::FloatingPanePipeline;

/// Interface for drawing the floating pane component.
pub trait FloatingPaneDrawer<'a> {
    fn draw_floating_pane(&mut self, pipeline: &'a FloatingPanePipeline);
}

impl<'a> FloatingPaneDrawer<'a> for RenderPass<'a> {
    /// Draws the floating pane if it is visible.
    fn draw_floating_pane(&mut self, pipeline: &'a FloatingPanePipeline) {
        if pipeline.bindings.floating_pane.is_visible {
            self.set_pipeline(&pipeline.render_pipeline);
            self.set_bind_group(0, &pipeline.bind_group, &[]);
            self.draw(0..3, 0..1);
        }
    }
}
