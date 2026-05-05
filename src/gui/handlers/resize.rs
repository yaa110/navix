use crate::gui::Context;

pub struct SurfaceResizedHandler;

impl SurfaceResizedHandler {
    pub fn handle(ctx: &mut Context, width: u32, height: u32) {
        ctx.renderer.screen.width = width;
        ctx.renderer.screen.height = height;
        ctx.window.request_redraw();
    }
}
