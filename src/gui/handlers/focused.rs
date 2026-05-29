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

        if ctx.keyboard_encoder.focus_tracking_mode {
            let seq = if focused { b"\x1b[I" } else { b"\x1b[O" };
            let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
            for pty in tab_bar.active_ptys() {
                if let Err(err) = pty.write(seq) {
                    tracing::error!(error = %err, "failed to write focus event");
                }
            }
        }
    }
}
