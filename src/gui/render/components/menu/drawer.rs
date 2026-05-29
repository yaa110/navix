use wgpu::RenderPass;

use crate::gui::render::components::menu::MenuPipeline;

/// Interface for drawing the menu component.
pub trait MenuDrawer<'a> {
    fn draw_menu(&mut self, pipeline: &'a MenuPipeline);
}

impl<'a> MenuDrawer<'a> for RenderPass<'a> {
    /// Draws the menu if it is visible.
    fn draw_menu(&mut self, pipeline: &'a MenuPipeline) {
        if pipeline.bindings.menu.is_visible {
            self.set_pipeline(&pipeline.render_pipeline);
            self.set_bind_group(0, &pipeline.bind_group, &[]);
            self.draw(0..3, 0..1);
        }
    }
}
