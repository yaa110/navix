use crate::gui::{
    Context,
    render::{Engine, operators::TabOperator},
};

/// Responds to window focus changes.
pub struct FocusedHandler;

impl FocusedHandler {
    pub fn handle(ctx: &Context, engine: &mut Engine, focused: bool) {
        if !focused {
            engine.tab_reset_pending_close();
            if engine.escape(ctx) {
                ctx.window.request_redraw();
            }
        }

        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        let has_focus_tracking = tab_bar
            .active_ptys()
            .iter()
            .any(|p| p.keyboard_encoder().focus_tracking_mode);
        if has_focus_tracking {
            let seq = if focused { b"\x1b[I" } else { b"\x1b[O" };
            for pty in tab_bar.active_ptys() {
                pty.write(seq);
            }
        }
    }
}
