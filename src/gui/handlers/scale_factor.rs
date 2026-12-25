use winit::event::SurfaceSizeWriter;

use crate::gui::{
    Context,
    render::{Engine, operators::FloatingPaneOperator},
};

/// Responds to scale factor changes (DPI updates).
pub struct ScaleFactorChangedHandler;

impl ScaleFactorChangedHandler {
    /// Updates the application scale factor and reconfigures the UI.
    pub fn handle(
        ctx: &mut Context,
        engine: &mut Engine,
        scale_factor: f64,
        _surface_size_writer: SurfaceSizeWriter,
    ) {
        ctx.screen.scale_factor = (scale_factor * ctx.config.scale_factor) as _;
        let size = ctx.window.surface_size();
        ctx.screen.width = size.width.max(1);
        ctx.screen.height = size.height.max(1);
        ctx.glyph_size =
            Context::measure_glyph(&ctx.config, ctx.font_size, ctx.screen.scale_factor);
        let tab_bar = &mut engine.renderer.chrome.pipeline.bindings.tab_bar;
        for pane_state in tab_bar.panes.values_mut() {
            pane_state.set_glyph_metrics(ctx.glyph_size.0, ctx.glyph_size.1);
        }
        if engine.floating_pane_is_visible() {
            engine.floating_pane_resize(ctx, 0.0, 0.0);
        }
        engine.configure(ctx);
        ctx.window.request_redraw();
    }
}
