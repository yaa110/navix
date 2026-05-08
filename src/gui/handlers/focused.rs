use crate::gui::Context;

pub struct FocusedHandler;

impl FocusedHandler {
    pub fn handle(ctx: &Context, focused: bool) {
        if focused {
            ctx.window.request_redraw();
        }
    }
}
