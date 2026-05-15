use winit::{
    event::{ElementState, KeyEvent, Modifiers},
    keyboard::PhysicalKey,
    monitor::Fullscreen,
};

use crate::{
    gui::{Context, Engine},
    manifest::{Action, KeyBinding},
};

pub struct KeyboardInputHandler;

pub struct ModifiersChangedHandler;

impl KeyboardInputHandler {
    pub fn handle(ctx: &mut Context, engine: &mut Engine, conf_path: &str, event: KeyEvent) {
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
                if Self::on_action(ctx, engine, conf_path, action) {
                    ctx.window.request_redraw();
                }
                return;
            }
        }

        // TODO pass the key to the terminal
    }

    fn on_action(ctx: &mut Context, engine: &mut Engine, conf_path: &str, action: Action) -> bool {
        match action {
            Action::Clear => false, // TODO
            Action::ConfigReload => ctx
                .reload_config(engine, conf_path)
                .map_err(|err| {
                    tracing::error!(
                        error = %err, path = conf_path,
                        "failed to reload config"
                    );
                })
                .unwrap_or(false),
            Action::Copy => false,                     // TODO
            Action::FontSizeDecrease => false,         // TODO
            Action::FontSizeIncrease => false,         // TODO
            Action::FontSizeReset => false,            // TODO
            Action::PaneBroadcast => false,            // TODO
            Action::PaneClose => false,                // TODO
            Action::PaneCloseOthers => false,          // TODO
            Action::PaneGotoDown => false,             // TODO
            Action::PaneGotoLeft => false,             // TODO
            Action::PaneGotoRight => false,            // TODO
            Action::PaneGotoUp => false,               // TODO
            Action::PaneNewDown => false,              // TODO
            Action::PaneNewFloating => false,          // TODO
            Action::PaneNewLeft => false,              // TODO
            Action::PaneNewRight => false,             // TODO
            Action::PaneNewStack => false,             // TODO
            Action::PaneNewUp => false,                // TODO
            Action::PaneResizeDown => false,           // TODO
            Action::PaneResizeEqualize => false,       // TODO
            Action::PaneResizeLeft => false,           // TODO
            Action::PaneResizeRight => false,          // TODO
            Action::PaneResizeUp => false,             // TODO
            Action::PaneSwapDown => false,             // TODO
            Action::PaneSwapLeft => false,             // TODO
            Action::PaneSwapRight => false,            // TODO
            Action::PaneSwapUp => false,               // TODO
            Action::PaneZoom => false,                 // TODO
            Action::Paste => false,                    // TODO
            Action::PrefixInvalidCombination => false, // TODO
            Action::PrefixMode => false,               // TODO
            Action::Save => false,                     // TODO
            Action::ScrollBottom => false,             // TODO
            Action::ScrollDown => false,               // TODO
            Action::ScrollPageDown => false,           // TODO
            Action::ScrollPageUp => false,             // TODO
            Action::ScrollTop => false,                // TODO
            Action::ScrollUp => false,                 // TODO
            Action::Search => false,                   // TODO
            Action::SelectAll => false,                // TODO
            Action::SelectDown => false,               // TODO
            Action::SelectLeft => false,               // TODO
            Action::SelectLineEnd => false,            // TODO
            Action::SelectLineStart => false,          // TODO
            Action::SelectPageDown => false,           // TODO
            Action::SelectPageUp => false,             // TODO
            Action::SelectRight => false,              // TODO
            Action::SelectUp => false,                 // TODO
            Action::SettingsOpen => false,             // TODO
            Action::TabClose => false,                 // TODO
            Action::TabCloseOthers => false,           // TODO
            Action::TabGoto1 => false,                 // TODO
            Action::TabGoto2 => false,                 // TODO
            Action::TabGoto3 => false,                 // TODO
            Action::TabGoto4 => false,                 // TODO
            Action::TabGoto5 => false,                 // TODO
            Action::TabGoto6 => false,                 // TODO
            Action::TabGoto7 => false,                 // TODO
            Action::TabGoto8 => false,                 // TODO
            Action::TabGoto9 => false,                 // TODO
            Action::TabGotoFirst => false,             // TODO
            Action::TabGotoLast => false,              // TODO
            Action::TabGotoNext => false,              // TODO
            Action::TabGotoPrevious => false,          // TODO
            Action::TabNew => false,                   // TODO
            Action::WindowFullscreen => {
                ctx.window
                    .set_fullscreen(if ctx.window.fullscreen().is_some() {
                        None
                    } else {
                        Some(Fullscreen::Borderless(None))
                    });
                false
            }
            Action::WindowMaximize => {
                ctx.window.set_maximized(!ctx.window.is_maximized());
                false
            }
            Action::WindowMinimize => {
                ctx.window.set_minimized(true);
                false
            }
        }
    }
}

impl ModifiersChangedHandler {
    pub fn handle(ctx: &mut Context, modifiers: Modifiers) {
        ctx.key_modifiers = modifiers.state()
    }
}
