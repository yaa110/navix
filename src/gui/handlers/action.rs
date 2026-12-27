use navix_bsp_tree::{Direction, Split};
use serde::{Deserialize, Deserializer, de::Error as _};
use strum::IntoEnumIterator as _;
use strum_macros::EnumIter;
use winit::{event_loop::ActiveEventLoop, monitor::Fullscreen};

use crate::{
    gui::{
        Context,
        handlers::{RedrawRequestedHandler, SearchHandler, ShortcutsHandler, close_window},
        render::{
            Engine, EventListener,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, EnumIter)]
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
    ScrollPromptPrevious,
    ScrollPromptNext,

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
    SearchClear,
    SearchNext,
    SearchPrevious,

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
    SetDefaultTerminal,

    PrefixMode,
    PrefixInvalidCombination,
}

impl Action {
    /// Group used by the keyboard-shortcuts browser.
    pub fn category(self) -> &'static str {
        match self {
            Self::TabClose(_)
            | Self::TabCloseOthers(_)
            | Self::TabGoto1
            | Self::TabGoto2
            | Self::TabGoto3
            | Self::TabGoto4
            | Self::TabGoto5
            | Self::TabGoto6
            | Self::TabGoto7
            | Self::TabGoto8
            | Self::TabGoto9
            | Self::TabGotoFirst
            | Self::TabGotoLast
            | Self::TabGotoNext
            | Self::TabGotoPrevious
            | Self::TabNew(_)
            | Self::TabPin(_) => "Tabs",
            Self::PaneBroadcast
            | Self::PaneClose(_)
            | Self::PaneCloseOthers(_)
            | Self::PaneCloseStack(_)
            | Self::PaneGotoDown
            | Self::PaneGotoLeft
            | Self::PaneGotoRight
            | Self::PaneGotoUp
            | Self::PaneOpenFloating
            | Self::PaneSplitHorizontal(_)
            | Self::PaneSplitVertical(_)
            | Self::PaneResizeDown
            | Self::PaneResizeEqualize
            | Self::PaneResizeLeft
            | Self::PaneResizeRight
            | Self::PaneResizeUp
            | Self::PaneStackAdd(_)
            | Self::PaneStackGotoNext
            | Self::PaneStackGotoPrevious
            | Self::PaneSwapDown
            | Self::PaneSwapLeft
            | Self::PaneSwapRight
            | Self::PaneSwapUp
            | Self::PaneZoom(_) => "Panes",
            Self::SelectAll
            | Self::SelectDown
            | Self::SelectLeft
            | Self::SelectLineEnd
            | Self::SelectLineStart
            | Self::SelectPageDown
            | Self::SelectPageUp
            | Self::SelectRight
            | Self::SelectUp => "Selection",
            Self::ScrollTop
            | Self::ScrollBottom
            | Self::ScrollPageUp
            | Self::ScrollPageDown
            | Self::ScrollUp
            | Self::ScrollDown
            | Self::ScrollPromptPrevious
            | Self::ScrollPromptNext => "Scrolling",
            Self::FontSizeDecrease
            | Self::FontSizeIncrease
            | Self::FontSizeReset
            | Self::Clear
            | Self::Copy
            | Self::Paste
            | Self::Search
            | Self::SearchClear
            | Self::SearchNext
            | Self::SearchPrevious
            | Self::Save
            | Self::Reset
            | Self::CaptureScreenshot
            | Self::Escape => "Terminal",
            Self::WindowFullscreen | Self::WindowMaximize | Self::WindowMinimize => "Window",
            _ => "Application",
        }
    }

    /// Display order of categories in the shortcuts browser.
    pub fn category_rank(self) -> u8 {
        match self.category() {
            "Tabs" => 0,
            "Panes" => 1,
            "Selection" => 2,
            "Scrolling" => 3,
            "Terminal" => 4,
            "Window" => 5,
            _ => 6,
        }
    }

    /// Kebab-case identifier used in `keymap.yaml` (e.g. `"tab-new"`, `"pane-split-vertical"`).
    pub fn kebab_name(self) -> String {
        let debug = format!("{self:?}");
        let base = debug.split('(').next().unwrap_or(debug.as_str());
        let mut out = String::with_capacity(base.len() + 6);
        for (i, ch) in base.chars().enumerate() {
            if ch.is_ascii_uppercase() && i > 0 {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
        }
        out
    }

    /// Parses a kebab-case action name (e.g. `"tab-new"`).
    pub fn from_kebab_name(name: &str) -> Option<Self> {
        Self::iter().find(|a| a.kebab_name() == name)
    }

    /// Human-readable action name (arguments stripped).
    pub fn label(self) -> String {
        let debug = format!("{self:?}");
        let base = debug.split('(').next().unwrap_or(debug.as_str());
        let mut out = String::with_capacity(base.len() + 4);
        let mut prev_alpha = false;
        let mut prev_digit = false;
        for ch in base.chars() {
            if (ch.is_ascii_uppercase() && (prev_alpha || prev_digit))
                || (ch.is_ascii_digit() && prev_alpha)
            {
                out.push(' ');
            }
            out.push(ch);
            prev_alpha = ch.is_ascii_lowercase();
            prev_digit = ch.is_ascii_digit();
        }
        out
    }
}

impl<'de> Deserialize<'de> for Action {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let name = String::deserialize(deserializer)?;
        Self::from_kebab_name(&name)
            .ok_or_else(|| D::Error::custom(format!("unknown action `{name}`")))
    }
}

impl ActionHandler {
    fn notify_quick_reload(ctx: &Context) {
        if matches!(ctx.mode, crate::gui::AppMode::Quick)
            && let Some(events) = &ctx.quick_events
        {
            events.push(crate::quick_terminal::events::QuickEvent::ReloadConfig);
        }
    }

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
            let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
            let total = sb.len();
            let alt_rows = sb.alt_rows.load(Ordering::Acquire);
            let reader = sb.reader.load(Ordering::Acquire).max(0) as usize;
            let viewport_start = total.saturating_sub(alt_rows).saturating_sub(reader);
            sel = Selection {
                active: true,
                anchor_row: viewport_start,
                anchor_col: 0,
                extent_row: viewport_start,
                extent_col: 0,
                mode: SelectionMode::Char,
            };
        }
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let cols = sb.cols() as i64;
        let total = sb.len() as i64;
        let mut er = sel.extent_row as i64;
        let mut ec = sel.extent_col as i64;
        if up {
            er = er.saturating_sub(dr as i64);
        } else {
            er = (er + dr as i64).min(total.saturating_sub(1));
        }
        if dr == 0 {
            ec += dc;
        }
        er = er.max(0).min(total.saturating_sub(1));
        if ec < 0 {
            ec = 0;
        } else if ec >= cols {
            ec = cols.saturating_sub(1);
        }
        sel.extent_row = er as usize;
        sel.extent_col = ec as usize;

        // Keyboard selection must keep the extent visible: scroll the
        // viewport when the selection reaches the top/bottom edge.
        let visible = sb.alt_rows.load(Ordering::Acquire);
        let reader = sb.reader.load(Ordering::Acquire).max(0) as usize;
        let viewport_start = total
            .saturating_sub(visible as i64)
            .saturating_sub(reader as i64);
        let viewport_end = viewport_start + visible as i64;
        let max_reader = total.saturating_sub(visible as i64).max(0);
        let new_reader = if er < viewport_start {
            reader as i64 + (viewport_start - er)
        } else if er >= viewport_end {
            reader as i64 - (er - viewport_end + 1)
        } else {
            reader as i64
        };
        sb.reader.store(
            new_reader.clamp(0, max_reader),
            std::sync::atomic::Ordering::Release,
        );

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
            let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
            let total = sb.len();
            let alt_rows = sb.alt_rows.load(Ordering::Acquire);
            let reader = sb.reader.load(Ordering::Acquire).max(0) as usize;
            let viewport_start = total.saturating_sub(alt_rows).saturating_sub(reader);
            sel = Selection {
                active: true,
                anchor_row: viewport_start,
                anchor_col: 0,
                extent_row: viewport_start,
                extent_col: 0,
                mode: SelectionMode::Char,
            };
        }
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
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
        if !ctx.profile.allows_action(action) {
            return false;
        }
        if !matches!(
            action,
            Action::TabClose(None)
                | Action::PaneClose(None)
                | Action::PaneCloseStack(None)
                | Action::PrefixMode
        ) {
            engine.tab_reset_pending_close();
        }

        match action {
            Action::About => {
                const URL: &str = "https://github.com/yaa110/navix";
                #[cfg(target_os = "macos")]
                let _ = std::process::Command::new("open").arg(URL).spawn();
                #[cfg(target_os = "linux")]
                let _ = std::process::Command::new("xdg-open").arg(URL).spawn();
                false
            },
            Action::KeyboardShortcuts => ShortcutsHandler::open_or_toggle(ctx, engine),
            Action::Escape => engine.escape(ctx),
            Action::Clear => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                for pty in tab_bar.active_ptys() {
                    pty.clear();
                }
                ctx.window.request_redraw();
                true
            },
            Action::ConfigReload => {
                let reloaded = ctx
                    .reload_config(engine, conf_path)
                    .map_err(|err| {
                        tracing::error!(
                            error = %err, path = conf_path,
                            "failed to reload config"
                        );
                    })
                    .unwrap_or(false);
                Self::notify_quick_reload(ctx);
                reloaded
            },
            Action::CaptureScreenshot => {
                let dir = directories::UserDirs::new()
                    .and_then(|dirs| dirs.desktop_dir().map(std::path::Path::to_path_buf))
                    .or_else(|| {
                        std::env::var_os("HOME")
                            .map(std::path::PathBuf::from)
                            .map(|home| home.join("Desktop"))
                    })
                    .unwrap_or_else(std::env::temp_dir);
                if let Err(err) = std::fs::create_dir_all(&dir) {
                    tracing::error!(error = %err, path = %dir.display(), "failed to create screenshot directory");
                    return false;
                }
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default();
                engine.pending_screenshot = Some(dir.join(format!(
                    "navix-screenshot-{}-{}.png",
                    ts.as_secs(),
                    ts.subsec_nanos()
                )));
                ctx.window.request_redraw();
                true
            },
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
                let extras = pty
                    .extra_table
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let text = pty
                    .scrollback
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .selected_text_with_extras(sr, sc, er, ec, &extras);
                let _ = crate::utils::clipboard::write_text(&text);
                false
            },
            Action::FontSizeDecrease | Action::FontSizeIncrease | Action::FontSizeReset => {
                let default_size = ctx.config.terminal.font_size;
                let new_size = match action {
                    Action::FontSizeDecrease => (ctx.font_size - 1.0).max(6.0),
                    Action::FontSizeIncrease => (ctx.font_size + 1.0).min(72.0),
                    Action::FontSizeReset => default_size,
                    _ => ctx.font_size,
                };
                if (new_size - ctx.font_size).abs() <= f32::EPSILON {
                    return false;
                }
                ctx.font_size = new_size;
                let glyph_size = crate::gui::Context::measure_glyph(
                    &ctx.config,
                    new_size,
                    ctx.screen.scale_factor,
                );
                ctx.glyph_size = glyph_size;
                let tab_bar = &mut engine.renderer.chrome.pipeline.bindings.tab_bar;
                for pane_state in tab_bar.panes.values_mut() {
                    pane_state.set_glyph_metrics(glyph_size.0, glyph_size.1);
                }
                if engine.floating_pane_is_visible() {
                    engine.floating_pane_resize(ctx, 0.0, 0.0);
                }
                engine.renderer.term.clear_caches();
                engine
                    .renderer
                    .text
                    .on_config(ctx, &engine.device, &engine.queue);
                engine.configure(ctx);
                ctx.window.request_redraw();
                true
            },
            Action::PaneBroadcast => {
                engine.pane_broadcast(ctx);
                true
            },
            Action::PaneClose(mouse_pos) => {
                if matches!(engine.pane_close(ctx, mouse_pos), PaneCloseResult::CloseTab) {
                    Self::close_tab_guarded(
                        ctx,
                        engine,
                        event_loop,
                        conf_path,
                        None,
                        Action::PaneClose(None),
                    )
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
                    Self::close_tab_guarded(
                        ctx,
                        engine,
                        event_loop,
                        conf_path,
                        None,
                        Action::PaneCloseStack(None),
                    )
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
                let clipboard_text = crate::utils::clipboard::read_text().unwrap_or_default();
                if !clipboard_text.is_empty() {
                    let fp_visible = engine
                        .renderer
                        .floating_pane
                        .pipeline
                        .bindings
                        .floating_pane
                        .is_visible;
                    if fp_visible && let Some(ref pty) = engine.floating_pane_pty {
                        let data = if pty.keyboard_encoder().bracketed_paste_mode {
                            format!("\x1b[200~{}\x1b[201~", clipboard_text)
                        } else {
                            clipboard_text.clone()
                        };
                        pty.write(data.as_bytes());
                    } else {
                        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                        for pty in tab_bar.active_ptys() {
                            let data = if pty.keyboard_encoder().bracketed_paste_mode {
                                format!("\x1b[200~{}\x1b[201~", clipboard_text)
                            } else {
                                clipboard_text.clone()
                            };
                            pty.write(data.as_bytes());
                        }
                    }
                }
                false
            },
            Action::PrefixInvalidCombination => false,
            Action::PrefixMode => false,
            Action::Quit => {
                crate::gui::session::save_session(engine);
                close_window(ctx, event_loop);
                false
            },
            Action::Reset => {
                let fp = &engine
                    .renderer
                    .floating_pane
                    .pipeline
                    .bindings
                    .floating_pane;
                if fp.is_visible
                    && let Some(pty) = engine.floating_pane_pty.as_ref()
                {
                    let mut sel = pty.selection.get();
                    sel.active = false;
                    pty.selection.set(sel);
                    pty.scroll_accum.set(0.0);
                    pty.scroll_target.set(None);
                    pty.reset_terminal();
                    pty.write(b"\x0c");
                } else {
                    let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                    for pty in tab_bar.active_ptys() {
                        let mut sel = pty.selection.get();
                        sel.active = false;
                        pty.selection.set(sel);
                        pty.scroll_accum.set(0.0);
                        pty.scroll_target.set(None);
                        pty.reset_terminal();
                        pty.write(b"\x0c");
                    }
                }
                ctx.window.request_redraw();
                true
            },
            Action::Save => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                let ptys = tab_bar.active_ptys();
                let Some(pty) = ptys.first() else {
                    return false;
                };
                let (total, text) = {
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                    let total = sb.len();
                    let extras = pty
                        .extra_table
                        .read()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let text = sb.selected_text_with_extras(
                        0,
                        0,
                        total.saturating_sub(1),
                        sb.cols().saturating_sub(1),
                        &extras,
                    );
                    (total, text)
                };
                if total == 0 {
                    tracing::info!("save: scrollback is empty");
                    return false;
                }
                let dir = std::env::var_os("HOME")
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(std::env::temp_dir)
                    .join("Downloads");
                if let Err(err) = std::fs::create_dir_all(&dir) {
                    tracing::error!(error = %err, path = %dir.display(), "failed to create save directory");
                    return false;
                }
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default();
                let path = dir.join(format!(
                    "navix-scrollback-{}-{}.txt",
                    ts.as_secs(),
                    ts.subsec_nanos()
                ));
                match std::fs::write(&path, text.as_bytes()) {
                    Ok(()) => {
                        tracing::info!(path = %path.display(), bytes = text.len(), "saved scrollback")
                    },
                    Err(err) => {
                        tracing::error!(error = %err, path = %path.display(), "failed to save scrollback")
                    },
                }
                false
            },
            Action::ScrollBottom => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                if let Some(pty) = tab_bar.active_ptys().first() {
                    pty.scrollback
                        .read()
                        .unwrap_or_else(|e| e.into_inner())
                        .reader
                        .store(0, std::sync::atomic::Ordering::Release);
                }
                ctx.window.request_redraw();
                true
            },
            Action::ScrollDown => {
                let step = (3.0 * ctx.config.terminal.scroll_speed.clamp(0.1, 10.0))
                    .round()
                    .max(1.0) as i64;
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                if let Some(pty) = tab_bar.active_ptys().first() {
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                    let reader = sb.reader.load(std::sync::atomic::Ordering::Acquire);
                    sb.reader
                        .store((reader - step).max(0), std::sync::atomic::Ordering::Release);
                }
                ctx.window.request_redraw();
                true
            },
            Action::ScrollPageDown => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                if let Some(pty) = tab_bar.active_ptys().first() {
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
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
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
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
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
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
            Action::ScrollPromptPrevious | Action::ScrollPromptNext => {
                let go_prev = matches!(action, Action::ScrollPromptPrevious);
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                if let Some(pty) = tab_bar.active_ptys().first() {
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                    if sb.is_alt.load(std::sync::atomic::Ordering::Acquire) {
                        return false;
                    }
                    let total = sb.len();
                    let visible = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire);
                    let max_reader = total.saturating_sub(visible);
                    let reader = sb
                        .reader
                        .load(std::sync::atomic::Ordering::Acquire)
                        .clamp(0, max_reader as i64) as usize;
                    let current_top = max_reader.saturating_sub(reader);
                    let prompts = sb.prompt_rows.read().unwrap_or_else(|e| e.into_inner());
                    let target_row = if go_prev {
                        prompts.iter().rev().copied().find(|&r| r < current_top)
                    } else {
                        prompts
                            .iter()
                            .copied()
                            .find(|&r| r > current_top)
                            .or(Some(max_reader))
                    };
                    if let Some(row) = target_row {
                        let new_reader = max_reader.saturating_sub(row).min(max_reader) as i64;
                        pty.scroll_accum.set(0.0);
                        pty.scroll_target.set(None);
                        sb.reader
                            .store(new_reader, std::sync::atomic::Ordering::Release);
                        ctx.window.request_redraw();
                        return true;
                    }
                }
                false
            },
            Action::ScrollUp => {
                let step = (3.0 * ctx.config.terminal.scroll_speed.clamp(0.1, 10.0))
                    .round()
                    .max(1.0) as i64;
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                if let Some(pty) = tab_bar.active_ptys().first() {
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                    let total = sb.len() as i64;
                    let visible = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire) as i64;
                    let reader = sb.reader.load(std::sync::atomic::Ordering::Acquire);
                    let max_reader = (total - visible).max(0);
                    sb.reader.store(
                        (reader + step).min(max_reader),
                        std::sync::atomic::Ordering::Release,
                    );
                }
                ctx.window.request_redraw();
                true
            },
            Action::Search => SearchHandler::open_or_next(ctx, engine),
            Action::SearchNext => SearchHandler::step(ctx, engine, true),
            Action::SearchPrevious => SearchHandler::step(ctx, engine, false),
            Action::SearchClear => SearchHandler::clear(ctx, engine, true),
            Action::SelectAll => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                let ptys = tab_bar.active_ptys();
                let Some(pty) = ptys.first() else {
                    return false;
                };
                let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                let total = sb.len();
                let alt_rows = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire);
                let reader = sb.reader.load(std::sync::atomic::Ordering::Acquire).max(0) as usize;
                let start = total.saturating_sub(alt_rows).saturating_sub(reader);
                let end = (start + alt_rows).min(total).saturating_sub(1);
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
                    .unwrap_or_else(|e| e.into_inner())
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
                    .unwrap_or_else(|e| e.into_inner())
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
            Action::SettingsOpen => {
                // Singleton `Settings` tab running `navix config`.
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                if let Some(id) = tab_bar.find_settings() {
                    return engine.tab_select(ctx, id);
                }
                let path = std::path::Path::new(conf_path);
                if !path.exists()
                    && let Some(parent) = path.parent()
                {
                    let _ = std::fs::create_dir_all(parent);
                }
                let exe = std::env::current_exe().map_err(|err| {
                    tracing::error!(error = %err, "failed to resolve current exe for settings tab");
                    err
                });
                let Ok(exe) = exe else {
                    // Degraded fallback: open externally like before.
                    #[cfg(target_os = "macos")]
                    let _ = std::process::Command::new("open").arg(conf_path).spawn();
                    #[cfg(target_os = "linux")]
                    let _ = std::process::Command::new("xdg-open")
                        .arg(conf_path)
                        .spawn();
                    return false;
                };
                let mut envs = std::collections::HashMap::new();
                envs.insert("NAVIX_SETTINGS".to_owned(), "1".to_owned());
                envs.insert("NAVIX_CONFIG_PATH".to_owned(), conf_path.to_owned());
                envs.insert(
                    "NAVIX_APPEARANCE".to_owned(),
                    if ctx.is_dark { "dark" } else { "light" }.to_owned(),
                );
                let args = vec![
                    "config".to_owned(),
                    "--config".to_owned(),
                    conf_path.to_owned(),
                ];
                engine.tab_create_with_program(
                    ctx,
                    None,
                    "Settings",
                    ctx.config.tab.new_position,
                    &exe.to_string_lossy(),
                    &args,
                    &envs,
                )
            },
            Action::SetDefaultTerminal => {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    crate::quick_terminal::platform::set_default_terminal()
                }));
                match result {
                    Ok(Ok(())) => {
                        tracing::info!("set Navix as the default terminal");
                    },
                    Ok(Err(err)) => {
                        tracing::error!(error = %err, "failed to set Navix as the default terminal");
                    },
                    Err(_) => {
                        tracing::error!("panicked while setting Navix as the default terminal");
                    },
                }
                false
            },
            Action::TabClose(id) => Self::close_tab_guarded(
                ctx,
                engine,
                event_loop,
                conf_path,
                id,
                Action::TabClose(None),
            ),
            Action::TabCloseOthers(id) => {
                let had_settings = engine
                    .renderer
                    .chrome
                    .pipeline
                    .bindings
                    .tab_bar
                    .find_settings()
                    .is_some();
                let out = engine.tab_close_others(ctx, id);
                if had_settings
                    && engine
                        .renderer
                        .chrome
                        .pipeline
                        .bindings
                        .tab_bar
                        .find_settings()
                        .is_none()
                    && !engine.tab_is_empty()
                {
                    match ctx.reload_config(engine, conf_path) {
                        Ok(_) => Self::notify_quick_reload(ctx),
                        Err(err) => {
                            tracing::error!(error = %err, path = conf_path, "failed to reload config after settings tab closed")
                        },
                    }
                }
                out
            },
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

    fn close_tab_guarded(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        id: Option<TabId>,
        trigger: Action,
    ) -> bool {
        let target = id.unwrap_or_else(|| engine.tab_selected_id());
        let closed_settings = engine
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .find_settings()
            .is_some_and(|sid| sid == target);

        if engine.tab_is_pinned(target) && id.is_none() {
            if engine.tab_pending_close_id() == Some(target) {
                engine.tab_reset_pending_close();
                engine.hide_toast(ctx);
                engine.tab_close(ctx, target);
            } else {
                engine.tab_set_pending_close(target);
                let shortcut = ctx
                    .config
                    .keymap
                    .shortcut_for(trigger)
                    .or_else(|| ctx.config.keymap.shortcut_for(Action::TabClose(None)));
                let message = match shortcut {
                    Some(key) => format!("Pinned tab — press {key} again to close"),
                    None => "Pinned tab — press close shortcut again to close".to_owned(),
                };
                engine.show_toast(ctx, message, None);
                return true;
            }
        } else {
            engine.tab_close(ctx, target);
        }

        if engine.tab_is_empty() {
            close_window(ctx, event_loop);
        } else if closed_settings {
            match ctx.reload_config(engine, conf_path) {
                Ok(_) => Self::notify_quick_reload(ctx),
                Err(err) => {
                    tracing::error!(error = %err, path = conf_path, "failed to reload config after settings tab closed")
                },
            }
        }
        true
    }
}
