use winit::event::SurfaceSizeWriter;

use crate::gui::{Context, render::Engine};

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
        engine.update_screen(ctx);
        ctx.window.request_redraw();
    }
}
