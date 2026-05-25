use crate::gui::{
    Context,
    render::{Engine, operators::TabOperator},
};

pub struct FocusedHandler;

impl FocusedHandler {
    pub fn handle(ctx: &Context, engine: &mut Engine, focused: bool) {
        if !focused {
            engine.tab_reset_pending_close();
            if engine.escape(ctx) {
                ctx.window.request_redraw();
            }
        }
    }
}
