use crate::gui::{Context, Engine};

pub struct FocusedHandler;

impl FocusedHandler {
    pub fn handle(ctx: &Context, engine: &mut Engine, focused: bool) {
        if !focused {
            engine.tab_reset_pending_close();
            if engine.hide_menu() {
                ctx.window.request_redraw();
            }
        }
    }
}
