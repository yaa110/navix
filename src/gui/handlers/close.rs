use crate::gui::Context;
use winit::event_loop::ActiveEventLoop;

pub struct CloseRequestedHandler;

impl CloseRequestedHandler {
    pub fn handle(ctx: &mut Context, event_loop: &dyn ActiveEventLoop) {
        event_loop.exit()
    }
}
