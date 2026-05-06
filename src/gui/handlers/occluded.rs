use crate::gui::Context;

pub struct OccludedHandler;

impl OccludedHandler {
    pub fn handle(ctx: &mut Context, occluded: bool) {
        if !occluded {
            ctx.window.request_redraw();
        }
    }
}
