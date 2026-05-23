use crate::{
    gui::{
        Context, Engine,
        handlers::RedrawRequestedHandler,
        widgets::{PaneCloseResult, TabId},
    },
    manifest::TabPosition,
};
use navix_bsp_tree::{Direction, Split};
use serde::Deserialize;
use strum_macros::EnumIter;
use winit::{event_loop::ActiveEventLoop, monitor::Fullscreen};

pub struct ActionHandler;

pub type LogicalMousePosition = Option<(usize, usize)>;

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
            Action::Escape => engine.escape(),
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
                engine.pane_broadcast();
                true
            }
            Action::PaneClose(mouse_pos) => {
                if matches!(engine.pane_close(mouse_pos), PaneCloseResult::CloseTab) {
                    Self::handle(ctx, engine, event_loop, conf_path, Action::TabClose(None))
                } else {
                    true
                }
            }
            Action::PaneCloseOthers(mouse_pos) => engine.pane_close_others(mouse_pos),
            Action::PaneCloseStack(mouse_pos) => {
                if matches!(
                    engine.pane_stack_close(mouse_pos),
                    PaneCloseResult::CloseTab
                ) {
                    Self::handle(ctx, engine, event_loop, conf_path, Action::TabClose(None))
                } else {
                    true
                }
            }
            Action::PaneStackGotoNext => engine.pane_stack_activate(Direction::Down),
            Action::PaneStackGotoPrevious => engine.pane_stack_activate(Direction::Up),
            Action::PaneGotoDown => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_MOVE_STEP;
                    engine.floating_pane_move(0.0, FLOATING_PANE_MOVE_STEP);
                    true
                } else {
                    engine.pane_goto(Direction::Down)
                }
            }
            Action::PaneGotoLeft => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_MOVE_STEP;
                    engine.floating_pane_move(-FLOATING_PANE_MOVE_STEP, 0.0);
                    true
                } else {
                    engine.pane_goto(Direction::Left)
                }
            }
            Action::PaneGotoRight => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_MOVE_STEP;
                    engine.floating_pane_move(FLOATING_PANE_MOVE_STEP, 0.0);
                    true
                } else {
                    engine.pane_goto(Direction::Right)
                }
            }
            Action::PaneGotoUp => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_MOVE_STEP;
                    engine.floating_pane_move(0.0, -FLOATING_PANE_MOVE_STEP);
                    true
                } else {
                    engine.pane_goto(Direction::Up)
                }
            }
            Action::PaneSplitHorizontal(mouse_pos) => {
                engine.pane_split(mouse_pos, Split::Horizontal)
            }
            Action::PaneOpenFloating => {
                engine.pane_open_floating();
                true
            }
            Action::PaneSplitVertical(mouse_pos) => engine.pane_split(mouse_pos, Split::Vertical),
            Action::PaneStackAdd(mouse_pos) => engine.pane_stack_add(mouse_pos),
            Action::PaneResizeDown => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_RESIZE_STEP;
                    engine.floating_pane_resize(0.0, FLOATING_PANE_RESIZE_STEP);
                    true
                } else {
                    engine.pane_resize(Direction::Down, ctx.config.pane.resize_step)
                }
            }
            Action::PaneResizeLeft => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_RESIZE_STEP;
                    engine.floating_pane_resize(-FLOATING_PANE_RESIZE_STEP, 0.0);
                    true
                } else {
                    engine.pane_resize(Direction::Left, ctx.config.pane.resize_step)
                }
            }
            Action::PaneResizeRight => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_RESIZE_STEP;
                    engine.floating_pane_resize(FLOATING_PANE_RESIZE_STEP, 0.0);
                    true
                } else {
                    engine.pane_resize(Direction::Right, ctx.config.pane.resize_step)
                }
            }
            Action::PaneResizeUp => {
                if engine.floating_pane_is_visible() {
                    use crate::gui::widgets::FLOATING_PANE_RESIZE_STEP;
                    engine.floating_pane_resize(0.0, -FLOATING_PANE_RESIZE_STEP);
                    true
                } else {
                    engine.pane_resize(Direction::Up, ctx.config.pane.resize_step)
                }
            }
            Action::PaneResizeEqualize => engine.pane_equalize(ctx.config.pane.equalize_mode),
            Action::PaneSwapDown => engine.pane_swap(Direction::Down),
            Action::PaneSwapLeft => engine.pane_swap(Direction::Left),
            Action::PaneSwapRight => engine.pane_swap(Direction::Right),
            Action::PaneSwapUp => engine.pane_swap(Direction::Up),
            Action::PaneZoom(mouse_pos) => engine.pane_zoom(mouse_pos),
            Action::Paste => false, // TODO
            Action::PrefixInvalidCombination => false,
            Action::PrefixMode => false,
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
            Action::TabCloseOthers(id) => engine.tab_close_others(id),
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
