use crate::gui::handlers::action::Action;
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

        let PhysicalKey::Code(key) = event.physical_key else {
            return;
        };
        let binding = KeyBinding {
            key,
            modifiers: ctx.key_modifiers,
        };

        if is_pressed
            && !Self::is_modifier(key)
            && let Some(action) = ctx.config.keymap.action(binding)
        {
            if !event.repeat || Self::allow_repeat(action) {
                let dirty = ActionHandler::handle(ctx, engine, event_loop, conf_path, action);
                if dirty {
                    ctx.window.request_redraw();
                }
            }
            return;
        }

        if is_pressed {
            if let Some(text) = event.text.as_deref()
                && !text.is_empty()
            {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                for pty in tab_bar.active_ptys() {
                    if let Err(err) = pty.write(text.as_bytes()) {
                        tracing::error!(error = %err, "failed to write to pty");
                    }
                }
            }
        }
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
