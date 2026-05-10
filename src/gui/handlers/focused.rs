use crate::gui::{Context, Renderer};

pub struct FocusedHandler;

impl FocusedHandler {
    pub fn handle(ctx: &Context, renderer: &mut Renderer, focused: bool) {
        if !focused && renderer.chrome.menu.is_visible {
            // Click outside the window dismisses any open popup menu.
            renderer.chrome.menu.hide();
            renderer.render_menu();
        }
        ctx.window.request_redraw();
    }
}
