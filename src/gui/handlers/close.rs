use winit::event_loop::ActiveEventLoop;

/// Responds to window close requests.
pub struct CloseRequestedHandler;

impl CloseRequestedHandler {
    /// Signals the event loop to exit.
    pub fn handle(event_loop: &dyn ActiveEventLoop) {
        event_loop.exit()
    }
}
