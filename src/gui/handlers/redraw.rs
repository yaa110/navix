use crate::gui::Context;

pub struct RedrawRequestedHandler;

impl RedrawRequestedHandler {
    pub fn handle(ctx: &mut Context) {
        // TODO render should happen here

        if !ctx.is_visible {
            ctx.is_visible = true;
            ctx.window.set_visible(true);
        }
    }
}
