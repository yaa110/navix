use winit::{
    event::{ElementState, KeyEvent, Modifiers},
    event_loop::ActiveEventLoop,
    keyboard::{KeyCode, PhysicalKey},
};

use crate::gui::{
    Context,
    handlers::ActionHandler,
    render::{Engine, operators::TabOperator},
};

/// Responds to physical keyboard input.
pub struct KeyboardInputHandler;

/// Responds to modifier key changes (Ctrl, Shift, etc.).
pub struct ModifiersChangedHandler;

impl KeyboardInputHandler {
    pub fn handle(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        event: KeyEvent,
    ) {
        let is_pressed = matches!(event.state, ElementState::Pressed);
        if is_pressed && engine.tab_drag_end(ctx) {
            ctx.window.request_redraw();
        }

        let PhysicalKey::Code(key) = event.physical_key else {
            return;
        };
        let binding = crate::manifest::KeyBinding {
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
            let encoded = ctx.keyboard_encoder.encode_press(
                key,
                event.text.as_deref(),
                ctx.key_modifiers,
                event.repeat,
            );
            if !encoded.is_empty() {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                for pty in tab_bar.active_ptys() {
                    if let Err(err) = pty.write(encoded.as_bytes()) {
                        tracing::error!(error = %err, "failed to write to pty");
                    }
                }
            }
            return;
        }

        if let Some(encoded) = ctx.keyboard_encoder.encode_release(key, ctx.key_modifiers) {
            let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
            for pty in tab_bar.active_ptys() {
                if let Err(err) = pty.write(encoded.as_bytes()) {
                    tracing::error!(error = %err, "failed to write to pty");
                }
            }
        }
    }

    fn allow_repeat(action: crate::gui::handlers::Action) -> bool {
        matches!(
            action,
            crate::gui::handlers::Action::PaneResizeDown
                | crate::gui::handlers::Action::PaneResizeLeft
                | crate::gui::handlers::Action::PaneResizeRight
                | crate::gui::handlers::Action::PaneResizeUp
                | crate::gui::handlers::Action::PaneGotoDown
                | crate::gui::handlers::Action::PaneGotoLeft
                | crate::gui::handlers::Action::PaneGotoRight
                | crate::gui::handlers::Action::PaneGotoUp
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
    pub fn handle(ctx: &mut Context, modifiers: Modifiers) {
        ctx.key_modifiers = modifiers.state()
    }
}
