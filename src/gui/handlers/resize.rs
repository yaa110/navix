use crate::gui::{Context, render::Engine};

/// Responds to surface resize events.
pub struct SurfaceResizedHandler;

impl SurfaceResizedHandler {
    /// Updates screen dimensions and reconfigures the engine.
    pub fn handle(ctx: &mut Context, engine: &mut Engine, width: u32, height: u32) {
        ctx.screen.width = width;
        ctx.screen.height = height;
        engine.configure(ctx);
        ctx.window.request_redraw();
    }
}
