use crate::gui::{
    Context,
    render::{Engine, operators::TabOperator},
};

/// Responds to window focus changes.
pub struct FocusedHandler;

impl FocusedHandler {
    /// Resets pending UI states when window loses focus.
    pub fn handle(ctx: &Context, engine: &mut Engine, focused: bool) {
        if !focused {
            engine.tab_reset_pending_close();
            if engine.escape(ctx) {
                ctx.window.request_redraw();
            }
        }
    }
}
