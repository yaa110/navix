use crate::{
    gui::{
        Context,
        handlers::ActionHandler,
        render::{Engine, operators::TabOperator},
    },
    manifest::KeyBinding,
};
use winit::{
    event::{ElementState, KeyEvent, Modifiers},
    event_loop::ActiveEventLoop,
    keyboard::{KeyCode, PhysicalKey},
};

use crate::gui::handlers::action::Action;

/// Responds to physical keyboard input.
pub struct KeyboardInputHandler;

/// Responds to modifier key changes (Ctrl, Shift, etc.).
pub struct ModifiersChangedHandler;

impl KeyboardInputHandler {
    /// Dispatches keyboard events to actions or the terminal.
    pub fn handle(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        event: KeyEvent,
    ) {
        // TODO consider raw terminal modes

        let is_pressed = matches!(event.state, ElementState::Pressed);
        if is_pressed && engine.tab_drag_end(ctx) {
            ctx.window.request_redraw();
        }

        if let PhysicalKey::Code(key) = event.physical_key {
            let binding = KeyBinding {
                key,
                modifiers: ctx.key_modifiers,
            };

            if is_pressed
                && !Self::is_modifier(key)
                && let Some(action) = ctx.config.keymap.action(binding)
                && (!event.repeat || Self::allow_repeat(action))
            {
                let dirty = ActionHandler::handle(ctx, engine, event_loop, conf_path, action);
                if dirty {
                    ctx.window.request_redraw();
                }
            }
        }

        // TODO pass the key to the terminal
    }

    fn allow_repeat(action: Action) -> bool {
        matches!(
            action,
            Action::PaneResizeDown
                | Action::PaneResizeLeft
                | Action::PaneResizeRight
                | Action::PaneResizeUp
                | Action::PaneGotoDown
                | Action::PaneGotoLeft
                | Action::PaneGotoRight
                | Action::PaneGotoUp
        )
    }

    fn is_modifier(key: KeyCode) -> bool {
        matches!(
            key,
            KeyCode::AltLeft
                | KeyCode::AltRight
                | KeyCode::ControlLeft
                | KeyCode::ControlRight
                | KeyCode::MetaLeft
                | KeyCode::MetaRight
                | KeyCode::ShiftLeft
                | KeyCode::ShiftRight
        )
    }
}

impl ModifiersChangedHandler {
    /// Updates the global modifier state in the context.
    pub fn handle(ctx: &mut Context, modifiers: Modifiers) {
        ctx.key_modifiers = modifiers.state()
    }
}
