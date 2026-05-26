use crate::gui::Context;

/// Responds to window occlusion events (e.g. window becoming visible).
pub struct OccludedHandler;

impl OccludedHandler {
    /// Requests a redraw if the window has become unoccluded.
    pub fn handle(ctx: &Context, occluded: bool) {
        if !occluded {
            ctx.window.request_redraw();
        }
    }
}
