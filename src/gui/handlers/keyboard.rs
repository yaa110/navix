use crate::{
    gui::{Context, Engine, handlers::ActionHandler},
    manifest::KeyBinding,
};
use winit::{
    event::{ElementState, KeyEvent, Modifiers},
    event_loop::ActiveEventLoop,
    keyboard::PhysicalKey,
};

pub struct KeyboardInputHandler;

pub struct ModifiersChangedHandler;

impl KeyboardInputHandler {
    pub fn handle(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        event: KeyEvent,
    ) {
        // TODO consider raw terminal modes
        // TODO consider event.state and repeat

        if let PhysicalKey::Code(key) = event.physical_key {
            let binding = KeyBinding {
                key,
                modifiers: ctx.key_modifiers,
            };

            if let Some(action) = ctx.config.keymap.action(binding) {
                if event.repeat || !matches!(event.state, ElementState::Pressed) {
                    return;
                }
                let dirty = ActionHandler::handle(ctx, engine, event_loop, conf_path, action);
                if dirty {
                    ctx.window.request_redraw();
                }
                return;
            }
        }

        // TODO pass the key to the terminal
    }
}

impl ModifiersChangedHandler {
    pub fn handle(ctx: &mut Context, modifiers: Modifiers) {
        ctx.key_modifiers = modifiers.state()
    }
}
