use winit::keyboard::ModifiersState;

use crate::gui::{
    Context,
    handlers::mouse,
    render::{Engine, operators::TabOperator},
};

/// Responds to window focus changes.
pub struct FocusedHandler;

impl FocusedHandler {
    pub fn handle(ctx: &mut Context, engine: &mut Engine, focused: bool) {
        if !focused {
            ctx.key_modifiers = ModifiersState::empty();
            mouse::reset_mouse_forward_state();
            engine.tab_reset_pending_close();
            let had_url = engine.renderer.term.hovered_url.take().is_some();
            if engine.escape(ctx) || had_url {
                ctx.window.request_redraw();
            }
        }

        let seq = if focused { b"\x1b[I" } else { b"\x1b[O" };
        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        for pty in tab_bar.active_ptys() {
            if pty.keyboard_encoder().focus_tracking_mode {
                pty.write(seq);
            }
        }
        if let Some(ref fp_pty) = engine.floating_pane_pty
            && fp_pty.keyboard_encoder().focus_tracking_mode
        {
            fp_pty.write(seq);
        }
    }
}
