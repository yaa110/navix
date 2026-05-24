use crate::gui::{Context, Engine};
use winit::event::SurfaceSizeWriter;

pub struct ScaleFactorChangedHandler;

impl ScaleFactorChangedHandler {
    pub fn handle(
        ctx: &mut Context,
        engine: &mut Engine,
        scale_factor: f64,
        mut surface_size_writer: SurfaceSizeWriter,
    ) {
        ctx.screen.scale_factor = (scale_factor * ctx.config.scale_factor) as _;
        if let Err(err) = surface_size_writer.request_surface_size(ctx.window.surface_size()) {
            tracing::error!(
                error = %err, scale_factor = scale_factor,
                "failed to request new surface size"
            );
        }
        engine.update_screen_uniforms(&ctx.screen);
        ctx.window.request_redraw();
    }
}
