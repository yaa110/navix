use winit::event_loop::ActiveEventLoop;

pub struct CloseRequestedHandler;

impl CloseRequestedHandler {
    pub fn handle(event_loop: &dyn ActiveEventLoop) {
        event_loop.exit()
    }
}
