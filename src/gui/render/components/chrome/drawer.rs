use wgpu::RenderPass;

use crate::gui::render::components::chrome::ChromePipeline;

/// Interface for drawing the chrome components.
pub trait ChromeDrawer<'a> {
    fn draw_chrome(&mut self, pipeline: &'a ChromePipeline);
}

impl<'a> ChromeDrawer<'a> for RenderPass<'a> {
    /// Draws the chrome elements using a full-screen triangle shader.
    fn draw_chrome(&mut self, pipeline: &'a ChromePipeline) {
        self.set_pipeline(&pipeline.render_pipeline);
        self.set_bind_group(0, &pipeline.bind_group, &[]);
        self.draw(0..3, 0..1);
    }
}
