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

    /// Draws Quick Terminal's edge borders over all content. Only thin edge
    /// strips are rasterized so scrolling and reflow are not taxed by another
    /// full-viewport blended pass.
    fn draw_quick_border(&mut self, pipeline: &'a ChromePipeline) {
        let state = &pipeline.bindings.state;
        if state.quick_border_edge() < 0.5 {
            return;
        }
        let width = state.resolution[0].max(0.0).round() as u32;
        let height = state.resolution[1].max(0.0).round() as u32;
        let thickness = state.scale_factor.max(1.0).ceil() as u32;
        let side = thickness.min(width / 2);
        if side == 0 || height == 0 {
            return;
        }
        let edge = state.quick_border_edge();

        self.set_pipeline(&pipeline.edge_border_pipeline);
        self.set_bind_group(0, &pipeline.bind_group, &[]);

        self.set_scissor_rect(0, 0, side, height);
        self.draw(0..3, 0..1);

        self.set_scissor_rect(width - side, 0, side, height);
        self.draw(0..3, 0..1);

        let inner_width = width.saturating_sub(side * 2);
        if inner_width > 0 {
            let horizontal_y = if edge >= 1.5 {
                0
            } else {
                height.saturating_sub(thickness)
            };
            let horizontal_height = thickness.min(height - horizontal_y);
            if horizontal_height > 0 {
                self.set_scissor_rect(side, horizontal_y, inner_width, horizontal_height);
                self.draw(0..3, 0..1);
            }
        }
        self.set_scissor_rect(0, 0, width, height);
    }
}
