use navix_bsp_tree::{Direction, Split};
use serde::Deserialize;
use strum_macros::EnumIter;
use winit::{event_loop::ActiveEventLoop, monitor::Fullscreen};

use crate::{
    gui::{
        Context,
        handlers::{RedrawRequestedHandler, close_window},
        render::{
            Engine,
            operators::{FloatingPaneOperator, PaneOperator, TabOperator},
        },
        widgets::{PaneCloseResult, TabId},
    },
    manifest::TabPosition,
};

/// Dispatches high-level application actions.
pub struct ActionHandler;

/// Represents a mouse position in terminal character coordinates.
pub type LogicalMousePosition = Option<(usize, usize)>;

/// Enumerates all possible actions that can be triggered by shortcuts or UI elements.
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
    PaneClose(LogicalMousePosition),
    PaneCloseOthers(LogicalMousePosition),
    PaneCloseStack(LogicalMousePosition),
    PaneGotoDown,
    PaneGotoLeft,
    PaneGotoRight,
    PaneGotoUp,
    PaneOpenFloating,
    PaneSplitHorizontal(LogicalMousePosition),
    PaneSplitVertical(LogicalMousePosition),
    PaneResizeDown,
    PaneResizeEqualize,
    PaneResizeLeft,
    PaneResizeRight,
    PaneResizeUp,
    PaneStackAdd(LogicalMousePosition),
    PaneStackGotoNext,
    PaneStackGotoPrevious,
    PaneSwapDown,
    PaneSwapLeft,
    PaneSwapRight,
    PaneSwapUp,
    PaneZoom(LogicalMousePosition),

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
    CaptureScreenshot,
    Clear,
    Copy,
    Escape,
    KeyboardShortcuts,
    Paste,
    Quit,
    Reset,
    Save,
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
    /// Executes the specified action, updating the engine and context.
    ///
    /// Returns true if the action requires a screen redraw.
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
            Action::About => false,             // TODO
            Action::KeyboardShortcuts => false, // TODO
            Action::Escape => engine.escape(ctx),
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
            Action::CaptureScreenshot => false, // TODO
            Action::Copy => false,              // TODO
            Action::FontSizeDecrease => false,  // TODO
            Action::FontSizeIncrease => false,  // TODO
            Action::FontSizeReset => false,     // TODO
            Action::PaneBroadcast => {
                engine.pane_broadcast(ctx);
                true
            },
            Action::PaneClose(mouse_pos) => {
                if matches!(engine.pane_close(ctx, mouse_pos), PaneCloseResult::CloseTab) {
                    Self::handle(ctx, engine, event_loop, conf_path, Action::TabClose(None))
                } else {
                    true
                }
            },
            Action::PaneCloseOthers(mouse_pos) => engine.pane_close_others(ctx, mouse_pos),
            Action::PaneCloseStack(mouse_pos) => {
                if matches!(
                    engine.pane_stack_close(ctx, mouse_pos),
                    PaneCloseResult::CloseTab
                ) {
                    Self::handle(ctx, engine, event_loop, conf_path, Action::TabClose(None))
                } else {
                    true
                }
            },
            Action::PaneStackGotoNext => engine.pane_stack_activate(ctx, Direction::Down),
            Action::PaneStackGotoPrevious => engine.pane_stack_activate(ctx, Direction::Up),
            Action::PaneGotoDown => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_MOVE_STEP;
                    engine.floating_pane_move(ctx, 0.0, FLOATING_PANE_MOVE_STEP);
                    true
                } else {
                    engine.pane_goto(ctx, Direction::Down)
                }
            },
            Action::PaneGotoLeft => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_MOVE_STEP;
                    engine.floating_pane_move(ctx, -FLOATING_PANE_MOVE_STEP, 0.0);
                    true
                } else {
                    engine.pane_goto(ctx, Direction::Left)
                }
            },
            Action::PaneGotoRight => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_MOVE_STEP;
                    engine.floating_pane_move(ctx, FLOATING_PANE_MOVE_STEP, 0.0);
                    true
                } else {
                    engine.pane_goto(ctx, Direction::Right)
                }
            },
            Action::PaneGotoUp => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_MOVE_STEP;
                    engine.floating_pane_move(ctx, 0.0, -FLOATING_PANE_MOVE_STEP);
                    true
                } else {
                    engine.pane_goto(ctx, Direction::Up)
                }
            },
            Action::PaneSplitHorizontal(mouse_pos) => {
                engine.pane_split(ctx, Split::Horizontal, mouse_pos)
            },
            Action::PaneOpenFloating => {
                engine.floating_pane_open(ctx);
                true
            },
            Action::PaneSplitVertical(mouse_pos) => {
                engine.pane_split(ctx, Split::Vertical, mouse_pos)
            },
            Action::PaneStackAdd(mouse_pos) => engine.pane_stack_add(ctx, mouse_pos),
            Action::PaneResizeDown => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_RESIZE_STEP;
                    engine.floating_pane_resize(ctx, 0.0, FLOATING_PANE_RESIZE_STEP);
                    true
                } else {
                    engine.pane_resize(ctx, Direction::Down)
                }
            },
            Action::PaneResizeLeft => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_RESIZE_STEP;
                    engine.floating_pane_resize(ctx, -FLOATING_PANE_RESIZE_STEP, 0.0);
                    true
                } else {
                    engine.pane_resize(ctx, Direction::Left)
                }
            },
            Action::PaneResizeRight => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_RESIZE_STEP;
                    engine.floating_pane_resize(ctx, FLOATING_PANE_RESIZE_STEP, 0.0);
                    true
                } else {
                    engine.pane_resize(ctx, Direction::Right)
                }
            },
            Action::PaneResizeUp => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_RESIZE_STEP;
                    engine.floating_pane_resize(ctx, 0.0, -FLOATING_PANE_RESIZE_STEP);
                    true
                } else {
                    engine.pane_resize(ctx, Direction::Up)
                }
            },
            Action::PaneResizeEqualize => engine.pane_equalize(ctx),
            Action::PaneSwapDown => engine.pane_swap(ctx, Direction::Down),
            Action::PaneSwapLeft => engine.pane_swap(ctx, Direction::Left),
            Action::PaneSwapRight => engine.pane_swap(ctx, Direction::Right),
            Action::PaneSwapUp => engine.pane_swap(ctx, Direction::Up),
            Action::PaneZoom(mouse_pos) => engine.pane_zoom(ctx, mouse_pos),
            Action::Paste => {
                let clipboard_text = arboard::Clipboard::new()
                    .ok()
                    .and_then(|mut c| c.get_text().ok())
                    .unwrap_or_default();
                if !clipboard_text.is_empty() {
                    let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                    let data = if ctx.keyboard_encoder.bracketed_paste_mode {
                        format!("\x1b[200~{}~\x1b[201~", clipboard_text)
                    } else {
                        clipboard_text
                    };
                    for pty in tab_bar.active_ptys() {
                        if let Err(err) = pty.write(data.as_bytes()) {
                            tracing::error!(error = %err, "failed to write paste to pty");
                        }
                    }
                }
                false
            },
            Action::PrefixInvalidCombination => false,
            Action::PrefixMode => false,
            Action::Quit => {
                close_window(ctx, event_loop);
                false
            },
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
                let target = id.unwrap_or_else(|| engine.tab_selected_id());
                if engine.tab_is_pinned(target) && id.is_none() {
                    if engine.tab_pending_close_id() == Some(target) {
                        engine.tab_reset_pending_close();
                        engine.tab_close(ctx, target);
                    } else {
                        engine.tab_set_pending_close(target);
                        return true;
                    }
                } else {
                    engine.tab_close(ctx, target);
                }

                if engine.tab_is_empty() {
                    close_window(ctx, event_loop);
                }
                true
            },
            Action::TabCloseOthers(id) => engine.tab_close_others(ctx, id),
            Action::TabGoto1 => engine.tab_select_index(ctx, 0),
            Action::TabGoto2 => engine.tab_select_index(ctx, 1),
            Action::TabGoto3 => engine.tab_select_index(ctx, 2),
            Action::TabGoto4 => engine.tab_select_index(ctx, 3),
            Action::TabGoto5 => engine.tab_select_index(ctx, 4),
            Action::TabGoto6 => engine.tab_select_index(ctx, 5),
            Action::TabGoto7 => engine.tab_select_index(ctx, 6),
            Action::TabGoto8 => engine.tab_select_index(ctx, 7),
            Action::TabGoto9 => engine.tab_select_index(ctx, 8),
            Action::TabGotoFirst => engine.tab_select_position(ctx, TabPosition::First),
            Action::TabGotoLast => engine.tab_select_position(ctx, TabPosition::Last),
            Action::TabGotoNext => engine.tab_select_position(ctx, TabPosition::Next),
            Action::TabGotoPrevious => engine.tab_select_position(ctx, TabPosition::Previous),
            Action::TabPin(id) => {
                let target = id.unwrap_or_else(|| engine.tab_selected_id());
                engine.tab_toggle_pin(ctx, target)
            },
            Action::TabNew(id) => {
                engine.tab_create(ctx, id, env!("CARGO_PKG_NAME"), ctx.config.tab.new_position);
                true
            },
            Action::WindowFullscreen => {
                if engine.escape(ctx) {
                    RedrawRequestedHandler::handle(ctx, engine);
                }
                ctx.window
                    .set_fullscreen(if ctx.window.fullscreen().is_some() {
                        None
                    } else {
                        Some(Fullscreen::Borderless(None))
                    });
                false
            },
            Action::WindowMaximize => {
                if engine.escape(ctx) {
                    RedrawRequestedHandler::handle(ctx, engine);
                }
                ctx.window.set_maximized(!ctx.window.is_maximized());
                false
            },
            Action::WindowMinimize => {
                if engine.escape(ctx) {
                    RedrawRequestedHandler::handle(ctx, engine);
                }
                ctx.window.set_minimized(true);
                false
            },
        }
    }
}
