use crate::gui::Context;
use winit::{
    event::{ElementState, KeyEvent},
    event_loop::ActiveEventLoop,
    keyboard::{Key, NamedKey},
};

pub struct KeyboardInputHandler;

impl KeyboardInputHandler {
    pub fn handle(ctx: &mut Context, event_loop: &dyn ActiveEventLoop, event: KeyEvent) {
        // TODO it is temp
        if event.logical_key == Key::Named(NamedKey::Escape) && event.state == ElementState::Pressed
        {
            event_loop.exit();
        }
    }
}
