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

        let is_pressed = matches!(event.state, ElementState::Pressed);
        if is_pressed && engine.tab_drag_end() {
            ctx.window.request_redraw();
        }

        if let PhysicalKey::Code(key) = event.physical_key {
            let binding = KeyBinding {
                key,
                modifiers: ctx.key_modifiers,
            };

            if let Some(action) = ctx.config.keymap.action(binding) {
                if event.repeat || !is_pressed {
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
