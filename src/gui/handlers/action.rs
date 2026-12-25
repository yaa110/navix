use serde::Deserialize;
use strum_macros::EnumIter;
use winit::{event_loop::ActiveEventLoop, monitor::Fullscreen};
use zepix_bsp_tree::{Direction, Split};

use crate::{
    gui::{
        Context,
        handlers::{RedrawRequestedHandler, close_window},
        render::{
            Engine, EventListener,
            operators::{FloatingPaneOperator, MenuOperator, PaneOperator, TabOperator},
        },
        widgets::{MenuCacheKey, MenuItem, PaneCloseResult, TabId},
    },
    manifest::TabPosition,
    term::pty::{Selection, SelectionMode},
};

/// Logical rectangle `(x, y, width, height)` for a pane.
pub type PaneBounds = (f32, f32, f32, f32);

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
            | Self::ScrollDown => "Scrolling",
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

/// Returns `true` when `haystack` contains `needle` either as a substring or
/// as an ordered fuzzy subsequence (case-insensitive; inputs already lowercase).
fn fuzzy_contains(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || haystack.contains(needle) {
        return true;
    }
    let mut chars = needle.chars();
    let mut target = match chars.next() {
        Some(c) => c,
        None => return true,
    };
    for h in haystack.chars() {
        if h == target {
            match chars.next() {
                Some(next) => target = next,
                None => return true,
            }
        }
    }
    false
}

impl ActionHandler {
    /// Rebuild the shortcuts browser menu from `engine.shortcuts` and the
    /// current filter query using fuzzy matching and modern keycap badges.
    pub(crate) fn refresh_shortcuts_menu(ctx: &Context, engine: &mut Engine) {
        let query = engine.shortcuts.query.trim().to_lowercase();
        let total = engine.shortcuts.entries.len();

        let matched_entries: Vec<&(String, String, String)> = engine
            .shortcuts
            .entries
            .iter()
            .filter(|(category, label, keys)| {
                if query.is_empty() {
                    return true;
                }
                fuzzy_contains(&label.to_lowercase(), &query)
                    || fuzzy_contains(&keys.to_lowercase(), &query)
                    || fuzzy_contains(&category.to_lowercase(), &query)
            })
            .collect();

        let matched = matched_entries.len();
        let badge = if query.is_empty() {
            format!("{total} shortcuts")
        } else {
            format!("{matched} of {total}")
        };

        let items: Vec<MenuItem> = {
            let mut items = Vec::with_capacity(matched + 16);
            items.push(MenuItem::Header {
                text: "KEYBOARD SHORTCUTS   ·   ↑↓ Scroll  ·  Esc Close".to_string(),
            });
            items.push(MenuItem::SearchInput {
                query: engine.shortcuts.query.clone(),
                placeholder: "Filter by action, category, or key…".to_string(),
                badge,
            });
            items.push(MenuItem::Splitter);

            let mut current_group = String::new();
            let mut rendered = 0usize;
            for (category, label, keys) in matched_entries {
                if *category != current_group {
                    if rendered > 0 {
                        items.push(MenuItem::Splitter);
                    }
                    items.push(MenuItem::Header {
                        text: category.to_uppercase(),
                    });
                    current_group = category.clone();
                }
                items.push(MenuItem::Shortcut {
                    label: label.clone(),
                    keys: keys.clone(),
                });
                rendered += 1;
            }
            if rendered == 0 {
                items.push(MenuItem::Header {
                    text: "No matching shortcuts — try another search term".to_string(),
                });
            }
            items
        };

        let width = 540.0_f32.min(ctx.screen.logical_width() - 32.0).max(320.0);
        let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
        let (x, y) = if menu.is_visible && menu.cache_key == MenuCacheKey::Shortcuts {
            (menu.x, menu.y)
        } else {
            ((ctx.screen.logical_width() - width) * 0.5, 64.0)
        };
        menu.set_items(MenuCacheKey::Shortcuts, items)
            .set_width(width);
        menu.show(ctx, x, y);
        engine.menu_render(ctx);
        ctx.window.request_redraw();
    }

    /// Returns the focused pane's PTY and logical bounds `(x, y, w, h)`.
    /// Prioritizes the floating pane when visible; ignores broadcast mode so
    /// search always targets the single focused pane.
    pub(crate) fn focused_pane_pty_and_bounds(
        engine: &Engine,
    ) -> Option<(&crate::term::pty::PtyHandle, PaneBounds)> {
        let fp = &engine
            .renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane;
        if fp.is_visible
            && let Some(ref pty) = engine.floating_pane_pty
        {
            use crate::gui::widgets::FLOATING_PANE_TOP_BAR_HEIGHT;
            return Some((
                pty,
                (
                    fp.x,
                    fp.y + FLOATING_PANE_TOP_BAR_HEIGHT,
                    fp.width.max(0.0),
                    (fp.height - FLOATING_PANE_TOP_BAR_HEIGHT).max(0.0),
                ),
            ));
        }

        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        let pane_state = tab_bar.panes.get(&tab_bar.state.selected)?;
        let stack = pane_state.stacks.get(&pane_state.focused)?;
        let pane = stack.panes.get(stack.active)?;
        let pty = pane.pty.as_ref()?;
        Some((
            pty,
            (
                stack.bounds.x,
                stack.bounds.y,
                stack.bounds.w,
                stack.bounds.h,
            ),
        ))
    }

    /// Returns true when the given PTY is on the normal shell screen (not a
    /// full-screen alternate-screen application like Vim/Neovim/Helix/less).
    pub(crate) fn is_shell_screen(pty: &crate::term::pty::PtyHandle) -> bool {
        !pty.scrollback
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .is_alt
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Scans `pty`'s scrollback buffer for case-insensitive occurrences of `query`.
    pub(crate) fn scan_scrollback_matches(
        pty: &crate::term::pty::PtyHandle,
        query: &str,
    ) -> Vec<(usize, usize, usize)> {
        let needle: Vec<char> = query.to_lowercase().chars().collect();
        if needle.is_empty() {
            return Vec::new();
        }
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let total = sb.len();
        let cols = sb.cols();
        let mut buf = vec![crate::term::scrollback::Cell::BLANK; cols];
        let mut matches = Vec::new();
        for row in 0..total {
            if sb.read_row(row, &mut buf).is_none() {
                continue;
            }
            let mut chars: Vec<(char, usize)> = Vec::with_capacity(cols);
            for (col, c) in buf.iter().enumerate() {
                if c.ch == crate::term::scrollback::WIDE_CONT || c.ch == '\0' {
                    continue;
                }
                let ch = if c.ch.is_control() { ' ' } else { c.ch };
                for lc in ch.to_lowercase() {
                    chars.push((lc, col));
                }
            }
            if chars.len() < needle.len() {
                continue;
            }
            let mut i = 0usize;
            while i + needle.len() <= chars.len() {
                if chars[i..i + needle.len()]
                    .iter()
                    .map(|(c, _)| *c)
                    .eq(needle.iter().copied())
                {
                    let start_col = chars[i].1;
                    let end_col = chars[i + needle.len() - 1].1.min(cols.saturating_sub(1));
                    matches.push((row, start_col, end_col));
                    i += needle.len().max(1);
                } else {
                    i += 1;
                }
            }
        }
        matches
    }

    /// Centers the viewport on `match_span` and selects it on `pty`.
    fn apply_pane_search_match(
        pty: &crate::term::pty::PtyHandle,
        match_span: Option<(usize, usize, usize)>,
    ) {
        use std::sync::atomic::Ordering;
        let Some((row, start_col, end_col)) = match_span else {
            let mut sel = pty.selection.get();
            sel.active = false;
            pty.selection.set(sel);
            return;
        };
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let total = sb.len();
        let visible = sb.alt_rows.load(Ordering::Acquire);
        let max_reader = total.saturating_sub(visible) as i64;
        let target = total.saturating_sub(row).saturating_sub(visible / 2);
        let reader = (target as i64).clamp(0, max_reader);
        sb.reader.store(reader, Ordering::Release);
        drop(sb);
        pty.scroll_target.set(None);
        pty.scroll_accum.set(0.0);
        pty.selection.set(Selection {
            active: true,
            anchor_row: row,
            anchor_col: start_col,
            extent_row: row,
            extent_col: end_col,
            mode: SelectionMode::Char,
        });
    }

    /// Shows or refreshes the floating search input bar at the bottom-right
    /// corner of the focused pane.
    pub(crate) fn refresh_search_bar(ctx: &Context, engine: &mut Engine) {
        let Some((bounds, query, badge)) =
            Self::focused_pane_pty_and_bounds(engine).map(|(pty, bounds)| {
                let st = pty.search.borrow();
                let badge = if st.query.is_empty() {
                    "Enter · Esc".to_string()
                } else if st.matches.is_empty() {
                    "0/0".to_string()
                } else {
                    let idx = st.current.unwrap_or(0).min(st.matches.len() - 1);
                    format!("{}/{}", idx + 1, st.matches.len())
                };
                (bounds, st.query.clone(), badge)
            })
        else {
            return;
        };

        let (pane_x, pane_y, pane_w, pane_h) = bounds;
        let width = 320.0_f32.min((pane_w - 24.0).max(200.0));
        let items = vec![MenuItem::SearchInput {
            query,
            placeholder: "Find…".to_string(),
            badge,
        }];

        engine.search_cursor_epoch = std::time::Instant::now();
        let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
        menu.set_items(MenuCacheKey::Search, items).set_width(width);
        menu.cursor_visible = true;
        let menu_h = menu.height();
        let x = (pane_x + pane_w - width - 12.0).max(pane_x + 8.0);
        let y = (pane_y + pane_h - menu_h - 12.0).max(pane_y + 8.0);
        menu.show(ctx, x, y);
        engine.menu_render(ctx);
        ctx.window.request_redraw();
    }

    /// Re-runs search for the focused pane's current query, selects the latest
    /// match (if any), and updates the floating search bar.
    pub(crate) fn search_update_query(ctx: &Context, engine: &mut Engine) {
        let Some((pty, _)) = Self::focused_pane_pty_and_bounds(engine) else {
            return;
        };
        if !Self::is_shell_screen(pty) {
            engine.escape(ctx);
            return;
        }
        let query = pty.search.borrow().query.clone();
        let matches = Self::scan_scrollback_matches(pty, &query);
        let selected = if matches.is_empty() {
            let mut st = pty.search.borrow_mut();
            st.matches = matches;
            st.current = None;
            st.highlight_active = false;
            None
        } else {
            let idx = matches.len() - 1;
            let span = matches[idx];
            let mut st = pty.search.borrow_mut();
            st.matches = matches;
            st.current = Some(idx);
            st.highlight_active = true;
            Some(span)
        };
        Self::apply_pane_search_match(pty, selected);
        Self::refresh_search_bar(ctx, engine);
    }

    /// Moves to the next (`forward = true`) or previous (`forward = false`)
    /// match in the focused pane's isolated search state. Works even after
    /// `SearchClear` or shell `<Enter>` using the pane's last search query.
    pub(crate) fn search_step(ctx: &Context, engine: &mut Engine, forward: bool) -> bool {
        let Some((pty, _)) = Self::focused_pane_pty_and_bounds(engine) else {
            return false;
        };
        if !Self::is_shell_screen(pty) {
            return false;
        }
        let query = pty.search.borrow().query.clone();
        if query.is_empty() {
            return false;
        }
        let matches = Self::scan_scrollback_matches(pty, &query);
        let selected = if matches.is_empty() {
            let mut st = pty.search.borrow_mut();
            st.matches = matches;
            st.current = None;
            st.highlight_active = false;
            None
        } else {
            let len = matches.len();
            let mut st = pty.search.borrow_mut();
            let next_idx = match st.current {
                Some(cur) if cur < len => {
                    if forward {
                        (cur + 1) % len
                    } else if cur == 0 {
                        len - 1
                    } else {
                        cur - 1
                    }
                },
                _ => len - 1,
            };
            let span = matches[next_idx];
            st.matches = matches;
            st.current = Some(next_idx);
            st.highlight_active = true;
            Some(span)
        };
        Self::apply_pane_search_match(pty, selected);
        let search_bar_open = {
            let menu = &engine.renderer.menu.pipeline.bindings.menu;
            menu.is_visible && menu.cache_key == MenuCacheKey::Search
        };
        if search_bar_open {
            Self::refresh_search_bar(ctx, engine);
        } else {
            ctx.window.request_redraw();
        }
        true
    }

    /// Clears the search highlight/selection on the focused pane while
    /// preserving the pane's last query and match index so `SearchNext` and
    /// `SearchPrevious` continue to work.
    pub(crate) fn search_clear(ctx: &Context, engine: &mut Engine, close_bar: bool) -> bool {
        let mut dirty = false;
        if let Some((pty, _)) = Self::focused_pane_pty_and_bounds(engine)
            && Self::is_shell_screen(pty)
        {
            let mut st = pty.search.borrow_mut();
            if st.highlight_active {
                st.highlight_active = false;
                dirty = true;
            }
            drop(st);
            let mut sel = pty.selection.get();
            if sel.active {
                sel.active = false;
                pty.selection.set(sel);
                dirty = true;
            }
        }
        if close_bar {
            let search_bar_open = {
                let menu = &engine.renderer.menu.pipeline.bindings.menu;
                menu.is_visible && menu.cache_key == MenuCacheKey::Search
            };
            if search_bar_open {
                dirty |= engine.escape(ctx);
            }
        }
        if dirty {
            ctx.window.request_redraw();
        }
        dirty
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
        if !matches!(action, Action::TabClose(None)) {
            engine.tab_reset_pending_close();
        }

        match action {
            Action::About => {
                const URL: &str = "https://github.com/yaa110/zepix";
                #[cfg(target_os = "macos")]
                let _ = std::process::Command::new("open").arg(URL).spawn();
                #[cfg(target_os = "linux")]
                let _ = std::process::Command::new("xdg-open").arg(URL).spawn();
                false
            },
            Action::KeyboardShortcuts => {
                let already_open = {
                    let menu = &engine.renderer.menu.pipeline.bindings.menu;
                    menu.is_visible && menu.cache_key == MenuCacheKey::Shortcuts
                };
                if already_open {
                    engine.escape(ctx);
                    return true;
                }

                let mut shortcuts = ctx.config.keymap.shortcuts();
                shortcuts.sort_by_key(|(action, _)| {
                    (action.category_rank(), action.label().to_lowercase())
                });
                let entries: Vec<(String, String, String)> = shortcuts
                    .into_iter()
                    .map(|(action, keys)| (action.category().to_string(), action.label(), keys))
                    .collect();
                engine.shortcuts.entries = entries;
                engine.shortcuts.query.clear();
                Self::refresh_shortcuts_menu(ctx, engine);
                true
            },
            Action::Escape => engine.escape(ctx),
            Action::Clear => {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                for pty in tab_bar.active_ptys() {
                    pty.clear();
                }
                ctx.window.request_redraw();
                true
            },
            Action::ConfigReload => ctx
                .reload_config(engine, conf_path)
                .map_err(|err| {
                    tracing::error!(
                        error = %err, path = conf_path,
                        "failed to reload config"
                    );
                })
                .unwrap_or(false),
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
                    "zepix-screenshot-{}-{}.png",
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
                if let Ok(mut clipboard) = arboard::Clipboard::new() {
                    let _ = clipboard.set_text(text);
                }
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
                    "zepix-scrollback-{}-{}.txt",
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
            Action::Search => {
                let Some((pty, _)) = Self::focused_pane_pty_and_bounds(engine) else {
                    return false;
                };
                // Search is only available for normal shells (not alt-screen apps like Vim).
                if !Self::is_shell_screen(pty) {
                    return false;
                }
                let already_open = {
                    let menu = &engine.renderer.menu.pipeline.bindings.menu;
                    menu.is_visible && menu.cache_key == MenuCacheKey::Search
                };
                if already_open {
                    return Self::search_step(ctx, engine, true);
                }
                Self::search_update_query(ctx, engine);
                true
            },
            Action::SearchNext => Self::search_step(ctx, engine, true),
            Action::SearchPrevious => Self::search_step(ctx, engine, false),
            Action::SearchClear => Self::search_clear(ctx, engine, true),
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
                // Singleton `Settings` tab running `zepix config`.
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
                envs.insert("ZEPIX_SETTINGS".to_owned(), "1".to_owned());
                envs.insert("ZEPIX_CONFIG_PATH".to_owned(), conf_path.to_owned());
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
            Action::TabClose(id) => {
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
                } else if closed_settings && let Err(err) = ctx.reload_config(engine, conf_path) {
                    tracing::error!(error = %err, path = conf_path, "failed to reload config after settings tab closed");
                }
                true
            },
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
                    && let Err(err) = ctx.reload_config(engine, conf_path)
                {
                    tracing::error!(error = %err, path = conf_path, "failed to reload config after settings tab closed");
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
}
