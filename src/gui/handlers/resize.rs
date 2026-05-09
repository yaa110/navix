use crate::gui::{Context, Renderer};

pub struct SurfaceResizedHandler;

impl SurfaceResizedHandler {
    pub fn handle(ctx: &mut Context, renderer: &mut Renderer, width: u32, height: u32) {
        ctx.screen.width = width;
        ctx.screen.height = height;
        renderer.update_scale_factor(&ctx.screen);
        renderer.configure(&ctx.screen);
        ctx.window.request_redraw();
    }
}
