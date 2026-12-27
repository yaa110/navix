use winit::event_loop::ActiveEventLoop;

use crate::gui::{AppMode, Context};

/// Responds to window close requests.
pub struct CloseRequestedHandler;

impl CloseRequestedHandler {
    pub fn handle(ctx: &Context, event_loop: &dyn ActiveEventLoop) {
        close_window(ctx, event_loop)
    }
}

/// Whether a normal close request should exit the event loop for this mode.
pub fn should_exit_on_close(mode: AppMode) -> bool {
    matches!(mode, AppMode::Main)
}

/// Hides the window and signals the event loop to exit for the main app.
///
/// Quick Terminal never exits its helper on close: it requests a reset/hide
/// through the runtime event queue instead.
///
/// Making the window invisible before exit avoids visible lag (1-2 s)
/// while the PTY thread pool shuts down, since killing blocking
/// commands like `yes` may take time.
pub fn close_window(ctx: &Context, event_loop: &dyn ActiveEventLoop) {
    ctx.window.set_visible(false);
    if !should_exit_on_close(ctx.mode) {
        if let Some(events) = &ctx.quick_events {
            events.push(crate::quick_terminal::events::QuickEvent::ResetAndHide);
        }
        return;
    }
    event_loop.exit();
}
