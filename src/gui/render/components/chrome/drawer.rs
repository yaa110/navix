use wgpu::RenderPass;

use crate::gui::render::components::chrome::ChromePipeline;

/// Interface for drawing the chrome components.
pub trait ChromeDrawer<'a> {
    fn draw_chrome(&mut self, pipeline: &'a ChromePipeline);
    fn draw_chrome_scrollbar(&mut self, pipeline: &'a ChromePipeline);
    fn draw_quick_border(&mut self, pipeline: &'a ChromePipeline);
}

impl<'a> ChromeDrawer<'a> for RenderPass<'a> {
    /// Draws the chrome elements using a full-screen triangle shader.
    fn draw_chrome(&mut self, pipeline: &'a ChromePipeline) {
        self.set_pipeline(&pipeline.render_pipeline);
        self.set_bind_group(0, &pipeline.bind_group, &[]);
        self.draw(0..3, 0..1);
    }

    /// Draws the horizontal tab bar scrollbar overlay on top of terminal panes.
    fn draw_chrome_scrollbar(&mut self, pipeline: &'a ChromePipeline) {
        if pipeline.bindings.tabs_scrollbar.uniform.is_visible < 0.5 {
            return;
        }
        self.set_pipeline(&pipeline.scrollbar_pipeline);
        self.set_bind_group(0, &pipeline.bind_group, &[]);
        self.draw(0..3, 0..1);
    }

    /// Draws Quick Terminal's exposed-edge hairline border over all content.
    fn draw_quick_border(&mut self, pipeline: &'a ChromePipeline) {
        self.set_pipeline(&pipeline.edge_border_pipeline);
        self.set_bind_group(0, &pipeline.bind_group, &[]);
        self.draw(0..3, 0..1);
    }
}
