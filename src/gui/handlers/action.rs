use crate::{
    gui::{Context, Engine, handlers::RedrawRequestedHandler, widgets::TabId},
    manifest::TabPosition,
};
use serde::Deserialize;
use strum_macros::EnumIter;
use winit::{event_loop::ActiveEventLoop, monitor::Fullscreen};

pub struct ActionHandler;

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, EnumIter)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    TabClose(Option<TabId>),
    TabCloseOthers(Option<TabId>),
    TabGoto1,
    TabGoto2,
    TabGoto3,
    TabGoto4,
    TabGoto5,
    TabGoto6,
    TabGoto7,
    TabGoto8,
    TabGoto9,
    TabGotoFirst,
    TabGotoLast,
    TabGotoNext,
    TabGotoPrevious,
    TabNew(Option<TabId>),
    TabPin(Option<TabId>),

    PaneBroadcast,
    PaneClose,
    PaneCloseOthers,
    PaneGotoDown,
    PaneGotoLeft,
    PaneGotoRight,
    PaneGotoUp,
    PaneNewDown,
    PaneNewFloating,
    PaneNewLeft,
    PaneNewRight,
    PaneNewStack,
    PaneNewUp,
    PaneResizeDown,
    PaneResizeEqualize,
    PaneResizeLeft,
    PaneResizeRight,
    PaneResizeUp,
    PaneSwapDown,
    PaneSwapLeft,
    PaneSwapRight,
    PaneSwapUp,
    PaneZoom,

    FontSizeDecrease,
    FontSizeIncrease,
    FontSizeReset,

    WindowFullscreen,
    WindowMaximize,
    WindowMinimize,

    ScrollTop,
    ScrollBottom,
    ScrollPageUp,
    ScrollPageDown,
    ScrollUp,
    ScrollDown,

    About,
    Clear,
    Copy,
    Paste,
    Quit,
    Reset,
    Save,
    CaptureScreenshot,
    Search,

    SelectAll,
    SelectDown,
    SelectLeft,
    SelectLineEnd,
    SelectLineStart,
    SelectPageDown,
    SelectPageUp,
    SelectRight,
    SelectUp,

    ConfigReload,
    SettingsOpen,

    PrefixMode,
    PrefixInvalidCombination,
}

impl ActionHandler {
    pub fn handle(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        action: Action,
    ) -> bool {
        if !matches!(action, Action::TabClose(None)) {
            engine.tab_reset_pending_close();
        }

        match action {
            Action::About => false, // TODO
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
            Action::CaptureScreenshot => false,        // TODO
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
            Action::Quit => {
                event_loop.exit();
                false
            }
            Action::Reset => false,           // TODO
            Action::Save => false,            // TODO
            Action::ScrollBottom => false,    // TODO
            Action::ScrollDown => false,      // TODO
            Action::ScrollPageDown => false,  // TODO
            Action::ScrollPageUp => false,    // TODO
            Action::ScrollTop => false,       // TODO
            Action::ScrollUp => false,        // TODO
            Action::Search => false,          // TODO
            Action::SelectAll => false,       // TODO
            Action::SelectDown => false,      // TODO
            Action::SelectLeft => false,      // TODO
            Action::SelectLineEnd => false,   // TODO
            Action::SelectLineStart => false, // TODO
            Action::SelectPageDown => false,  // TODO
            Action::SelectPageUp => false,    // TODO
            Action::SelectRight => false,     // TODO
            Action::SelectUp => false,        // TODO
            Action::SettingsOpen => false,    // TODO
            Action::TabClose(id) => {
                let target = id.unwrap_or_else(|| engine.selected_tab_id());
                if engine.tab_is_pinned(target) && id.is_none() {
                    // pinned tab closed by keyboard
                    if engine.tab_pending_close_id() == Some(target) {
                        engine.tab_reset_pending_close();
                        engine.tab_close(target);
                    } else {
                        engine.tab_set_pending_close(target);
                        return true;
                    }
                } else {
                    engine.tab_close(target);
                }

                if engine.tabs_is_empty() {
                    event_loop.exit();
                }
                true
            }
            Action::TabCloseOthers(id) => {
                engine.tab_close_others(id);
                true
            }
            Action::TabGoto1 => engine.tab_select_index(0),
            Action::TabGoto2 => engine.tab_select_index(1),
            Action::TabGoto3 => engine.tab_select_index(2),
            Action::TabGoto4 => engine.tab_select_index(3),
            Action::TabGoto5 => engine.tab_select_index(4),
            Action::TabGoto6 => engine.tab_select_index(5),
            Action::TabGoto7 => engine.tab_select_index(6),
            Action::TabGoto8 => engine.tab_select_index(7),
            Action::TabGoto9 => engine.tab_select_index(8),
            Action::TabGotoFirst => engine.tab_select_position(TabPosition::First),
            Action::TabGotoLast => engine.tab_select_position(TabPosition::Last),
            Action::TabGotoNext => engine.tab_select_position(TabPosition::Next),
            Action::TabGotoPrevious => engine.tab_select_position(TabPosition::Previous),
            Action::TabPin(id) => {
                let target = id.unwrap_or_else(|| engine.selected_tab_id());
                engine.tab_toggle_pin(target)
            }
            Action::TabNew(id) => {
                engine.tab_create(id, env!("CARGO_PKG_NAME"), ctx.config.tab.new_position);
                true
            }
            Action::WindowFullscreen => {
                if engine.hide_menu() {
                    RedrawRequestedHandler::handle(ctx, engine);
                }
                ctx.window
                    .set_fullscreen(if ctx.window.fullscreen().is_some() {
                        None
                    } else {
                        Some(Fullscreen::Borderless(None))
                    });
                false
            }
            Action::WindowMaximize => {
                if engine.hide_menu() {
                    RedrawRequestedHandler::handle(ctx, engine);
                }
                ctx.window.set_maximized(!ctx.window.is_maximized());
                false
            }
            Action::WindowMinimize => {
                if engine.hide_menu() {
                    RedrawRequestedHandler::handle(ctx, engine);
                }
                ctx.window.set_minimized(true);
                false
            }
        }
    }
}
