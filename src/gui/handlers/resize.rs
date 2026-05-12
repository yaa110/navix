use crate::gui::{Context, Engine};

pub struct SurfaceResizedHandler;

impl SurfaceResizedHandler {
    pub fn handle(ctx: &mut Context, engine: &mut Engine, width: u32, height: u32) {
        ctx.screen.width = width;
        ctx.screen.height = height;
        engine.update_scale_factor(&ctx.screen);
        engine.configure(&ctx.screen);
        ctx.window.request_redraw();
    }
}
