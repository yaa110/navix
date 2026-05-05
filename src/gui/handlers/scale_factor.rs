use crate::gui::Context;
use winit::event::SurfaceSizeWriter;

pub struct ScaleFactorChangedHandler;

impl ScaleFactorChangedHandler {
    pub fn handle(
        ctx: &mut Context,
        scale_factor: f64,
        mut surface_size_writer: SurfaceSizeWriter,
    ) {
        ctx.renderer.screen.scale_factor = scale_factor;
        if let Err(err) = surface_size_writer.request_surface_size(ctx.window.surface_size()) {
            tracing::error!(
                error = %err, scale_factor = scale_factor,
                "failed to request new surface size"
            );
        }
        ctx.window.request_redraw();
    }
}
