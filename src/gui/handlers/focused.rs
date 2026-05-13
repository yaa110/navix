use crate::gui::{Context, Engine};

pub struct FocusedHandler;

impl FocusedHandler {
    pub fn handle(ctx: &Context, engine: &mut Engine, focused: bool) {
        if !focused && engine.renderer.chrome.pipeline.bindings.menu.is_visible {
            // Click outside the window dismisses any open popup menu.
            engine.renderer.chrome.pipeline.bindings.menu.hide();
            engine.render_menu();
            ctx.window.request_redraw();
        }
    }
}
