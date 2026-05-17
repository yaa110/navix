use crate::gui::{Context, Engine};

pub struct FocusedHandler;

impl FocusedHandler {
    pub fn handle(ctx: &Context, engine: &mut Engine, focused: bool) {
        if !focused && engine.hide_menu() {
            ctx.window.request_redraw();
        }
    }
}
