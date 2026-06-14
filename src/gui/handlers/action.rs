use serde::Deserialize;
use strum_macros::EnumIter;
use winit::{event_loop::ActiveEventLoop, monitor::Fullscreen};
use zepix_bsp_tree::{Direction, Split};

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
    term::pty::{Selection, SelectionMode},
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
    /// Extends selection extent by (dc, dr). If `up` is true, moves in negative direction.
    fn extend_selection(ctx: &Context, engine: &Engine, dc: i64, dr: usize, up: bool) {
        use std::sync::atomic::Ordering;
        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        let ptys = tab_bar.active_ptys();
        let Some(pty) = ptys.first() else {
            return;
        };
        let mut sel = pty.selection.get();
        if !sel.active {
            let sb = pty.scrollback.read().unwrap();
            let total = sb.len();
            let alt_rows = sb.alt_rows.load(Ordering::Acquire);
            let viewport_start = total.saturating_sub(alt_rows);
            sel = Selection {
                active: true,
                anchor_row: viewport_start,
                anchor_col: 0,
                extent_row: viewport_start,
                extent_col: 0,
                mode: SelectionMode::Char,
            };
        }
        let sb = pty.scrollback.read().unwrap();
        let cols = sb.cols() as i64;
        let total = sb.len() as i64;
        let mut er = sel.extent_row as i64;
        let mut ec = sel.extent_col as i64;
        if up {
            er = er.saturating_sub(dr as i64);
            if dr == 0 {
                ec = ec.saturating_sub(dc);
            }
        } else {
            er = (er + dr as i64).min(total.saturating_sub(1));
            if dr == 0 {
                ec = (ec + dc).min(cols.saturating_sub(1));
            }
        }
        er = er.max(0).min(total.saturating_sub(1));
        if ec < 0 {
            ec = 0;
        } else if ec >= cols {
            ec = cols.saturating_sub(1);
        }
        sel.extent_row = er as usize;
        sel.extent_col = ec as usize;
        pty.selection.set(sel);
        ctx.window.request_redraw();
    }

    /// Extends selection extent to start or end of current line.
    fn extend_line_boundary(ctx: &Context, engine: &Engine, to_end: bool) {
        use std::sync::atomic::Ordering;
        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        let ptys = tab_bar.active_ptys();
        let Some(pty) = ptys.first() else {
            return;
        };
        let mut sel = pty.selection.get();
        if !sel.active {
            let sb = pty.scrollback.read().unwrap();
            let total = sb.len();
            let alt_rows = sb.alt_rows.load(Ordering::Acquire);
            let viewport_start = total.saturating_sub(alt_rows);
            sel = Selection {
                active: true,
                anchor_row: viewport_start,
                anchor_col: 0,
                extent_row: viewport_start,
                extent_col: 0,
                mode: SelectionMode::Char,
            };
        }
        let sb = pty.scrollback.read().unwrap();
        let cols = sb.cols();
        sel.extent_col = if to_end { cols.saturating_sub(1) } else { 0 };
        pty.selection.set(sel);
        ctx.window.request_redraw();
    }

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
            Action::Copy => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                let ptys = tab_bar.active_ptys();
                let Some(pty) = ptys.first() else {
                    return false;
                };
                let sel = pty.selection.get();
                if !sel.active {
                    return false;
                }
                let (sr, sc, er, ec) = sel.normalized();
                let text = pty.scrollback.read().unwrap().selected_text(sr, sc, er, ec);
                if let Ok(mut clipboard) = arboard::Clipboard::new() {
                    let _ = clipboard.set_text(text);
                }
                false
            },
            Action::FontSizeDecrease => false, // TODO
            Action::FontSizeIncrease => false, // TODO
            Action::FontSizeReset => false,    // TODO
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
                    for pty in tab_bar.active_ptys() {
                        let data = if pty.keyboard_encoder().bracketed_paste_mode {
                            format!("\x1b[200~{}~\x1b[201~", clipboard_text)
                        } else {
                            clipboard_text.clone()
                        };
                        pty.write(data.as_bytes());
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
            Action::Reset => false, // TODO
            Action::Save => false,  // TODO
            Action::ScrollBottom => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                if let Some(pty) = tab_bar.active_ptys().first() {
                    pty.scrollback
                        .read()
                        .unwrap()
                        .reader
                        .store(0, std::sync::atomic::Ordering::Release);
                }
                ctx.window.request_redraw();
                true
            },
            Action::ScrollDown => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                if let Some(pty) = tab_bar.active_ptys().first() {
                    let sb = pty.scrollback.read().unwrap();
                    let reader = sb.reader.load(std::sync::atomic::Ordering::Acquire);
                    sb.reader
                        .store((reader - 3).max(0), std::sync::atomic::Ordering::Release);
                }
                ctx.window.request_redraw();
                true
            },
            Action::ScrollPageDown => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                if let Some(pty) = tab_bar.active_ptys().first() {
                    let sb = pty.scrollback.read().unwrap();
                    let visible = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire) as i64;
                    let reader = sb.reader.load(std::sync::atomic::Ordering::Acquire);
                    sb.reader.store(
                        (reader - visible).max(0),
                        std::sync::atomic::Ordering::Release,
                    );
                }
                ctx.window.request_redraw();
                true
            },
            Action::ScrollPageUp => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                if let Some(pty) = tab_bar.active_ptys().first() {
                    let sb = pty.scrollback.read().unwrap();
                    let total = sb.len() as i64;
                    let visible = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire) as i64;
                    let reader = sb.reader.load(std::sync::atomic::Ordering::Acquire);
                    let max_reader = (total - visible).max(0);
                    sb.reader.store(
                        (reader + visible).min(max_reader),
                        std::sync::atomic::Ordering::Release,
                    );
                }
                ctx.window.request_redraw();
                true
            },
            Action::ScrollTop => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                if let Some(pty) = tab_bar.active_ptys().first() {
                    let sb = pty.scrollback.read().unwrap();
                    let total = sb.len() as i64;
                    let visible = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire) as i64;
                    sb.reader.store(
                        (total - visible).max(0),
                        std::sync::atomic::Ordering::Release,
                    );
                }
                ctx.window.request_redraw();
                true
            },
            Action::ScrollUp => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                if let Some(pty) = tab_bar.active_ptys().first() {
                    let sb = pty.scrollback.read().unwrap();
                    let total = sb.len() as i64;
                    let visible = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire) as i64;
                    let reader = sb.reader.load(std::sync::atomic::Ordering::Acquire);
                    let max_reader = (total - visible).max(0);
                    sb.reader.store(
                        (reader + 3).min(max_reader),
                        std::sync::atomic::Ordering::Release,
                    );
                }
                ctx.window.request_redraw();
                true
            },
            Action::Search => false, // TODO
            Action::SelectAll => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                let ptys = tab_bar.active_ptys();
                let Some(pty) = ptys.first() else {
                    return false;
                };
                let sb = pty.scrollback.read().unwrap();
                let total = sb.len();
                let alt_rows = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire);
                let start = total.saturating_sub(alt_rows);
                let end = total.saturating_sub(1);
                if end > start || (end == start && alt_rows > 0) {
                    let cols = sb.cols();
                    pty.selection.set(Selection {
                        active: true,
                        anchor_row: start,
                        anchor_col: 0,
                        extent_row: end,
                        extent_col: cols.saturating_sub(1),
                        mode: SelectionMode::Char,
                    });
                    ctx.window.request_redraw();
                    return true;
                }
                false
            },
            Action::SelectDown => {
                Self::extend_selection(ctx, engine, 0, 1, false);
                true
            },
            Action::SelectLeft => {
                Self::extend_selection(ctx, engine, -1, 0, true);
                true
            },
            Action::SelectLineEnd => {
                Self::extend_line_boundary(ctx, engine, true);
                true
            },
            Action::SelectLineStart => {
                Self::extend_line_boundary(ctx, engine, false);
                true
            },
            Action::SelectPageDown => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                let ptys = tab_bar.active_ptys();
                let Some(pty) = ptys.first() else {
                    return false;
                };
                let alt_rows = pty
                    .scrollback
                    .read()
                    .unwrap()
                    .alt_rows
                    .load(std::sync::atomic::Ordering::Acquire);
                Self::extend_selection(ctx, engine, 0, alt_rows, false);
                true
            },
            Action::SelectPageUp => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                let ptys = tab_bar.active_ptys();
                let Some(pty) = ptys.first() else {
                    return false;
                };
                let alt_rows = pty
                    .scrollback
                    .read()
                    .unwrap()
                    .alt_rows
                    .load(std::sync::atomic::Ordering::Acquire);
                Self::extend_selection(ctx, engine, 0, alt_rows, true);
                true
            },
            Action::SelectRight => {
                Self::extend_selection(ctx, engine, 1, 0, true);
                true
            },
            Action::SelectUp => {
                Self::extend_selection(ctx, engine, 0, 1, true);
                true
            },
            Action::SettingsOpen => false, // TODO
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
