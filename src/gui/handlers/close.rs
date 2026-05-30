use winit::event_loop::ActiveEventLoop;

use crate::gui::Context;

/// Responds to window close requests.
pub struct CloseRequestedHandler;

impl CloseRequestedHandler {
    pub fn handle(ctx: &Context, event_loop: &dyn ActiveEventLoop) {
        close_window(ctx, event_loop)
    }
}

/// Hides the window and signals the event loop to exit.
///
/// Making the window invisible before exit avoids visible lag (1-2 s)
/// while the PTY thread pool shuts down, since killing blocking
/// commands like `yes` may take time.
pub fn close_window(ctx: &Context, event_loop: &dyn ActiveEventLoop) {
    ctx.window.set_visible(false);
    event_loop.exit();
}
