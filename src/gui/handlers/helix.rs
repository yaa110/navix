use std::sync::atomic::Ordering;

use winit::{
    event::KeyEvent,
    keyboard::{KeyCode, ModifiersState},
};

use crate::{
    gui::{
        Context,
        handlers::{Action, PaneBounds, SearchHandler, ShortcutTarget},
        render::{Engine, operators::MenuOperator},
        widgets::{MenuCacheKey, MenuItem, TextInputOutcome},
    },
    term::{
        bidi,
        helix::{
            HelixMode, HelixPending, HelixSearchSnapshot, HelixState, HelixTextObject,
            HelixWordMotion, apply_text_object, apply_word_label, build_word_labels,
            collapse_selection, find_char, first_match_index_from_viewport, goto_row_boundary,
            goto_scroll_boundary, keep_cursor_with_viewport_scroll, move_cursor_steps,
            move_cursor_to_click, move_word, move_word_long, page_scroll, select_all, select_lines,
            select_search_match, trim_selection,
        },
        pty::{CursorRenderState, PtyHandle, Selection},
    },
    utils::clipboard,
};

pub(crate) const HELIX_BADGE_HEIGHT: f32 = 26.0;
const HELIX_SEARCH_GAP: f32 = 6.0;
const HELIX_DIALOG_WIDTH: f32 = 540.0;

pub struct HelixController;

enum UiAction {
    None,
    RefreshSearch,
    HideMenu,
    OpenShortcuts,
}

struct KeyOutcome {
    dirty: bool,
    ui: UiAction,
    exit: bool,
}

impl Default for KeyOutcome {
    fn default() -> Self {
        Self {
            dirty: false,
            ui: UiAction::None,
            exit: false,
        }
    }
}

struct SearchBarData {
    query: String,
    cursor: usize,
    selection: Option<(usize, usize)>,
    case_sensitive: bool,
    badge: String,
}

impl HelixController {
    fn focused_pane(engine: &Engine) -> Option<(&PtyHandle, PaneBounds)> {
        SearchHandler::focused_pane_pty_and_bounds(engine)
    }

    pub(crate) fn is_active_focused(engine: &Engine) -> bool {
        Self::focused_pane(engine).is_some_and(|(pty, _)| pty.helix.borrow().is_some())
    }

    fn is_layout_exit_action(action: Action) -> bool {
        matches!(
            action,
            Action::PaneSplitHorizontal(_)
                | Action::PaneSplitVertical(_)
                | Action::PaneResizeDown
                | Action::PaneResizeEqualize
                | Action::PaneResizeLeft
                | Action::PaneResizeRight
                | Action::PaneResizeUp
                | Action::PaneSwapDown
                | Action::PaneSwapLeft
                | Action::PaneSwapRight
                | Action::PaneSwapUp
                | Action::PaneStackAdd(_)
                | Action::PaneZoom(_)
        )
    }

    /// Enters Helix mode for the focused pane when eligible, or exits it when
    /// already active.
    pub(crate) fn toggle(ctx: &Context, engine: &mut Engine) -> bool {
        let active =
            Self::focused_pane(engine).is_some_and(|(pty, _)| pty.helix.borrow().is_some());
        if active {
            return Self::exit_focused(ctx, engine);
        }
        if Self::enter_focused(ctx, engine) {
            return true;
        }
        // Only explain entry failure when a foreground command owns the PTY;
        // empty history or other non-busy states stay silent.
        let (foreground_command, alt_screen) =
            Self::focused_pane(engine).map_or((false, false), |(pty, _)| {
                (
                    pty.helix_other_command_foreground(),
                    !SearchHandler::is_shell_screen(pty),
                )
            });
        if foreground_command && !alt_screen {
            engine.show_toast(
                ctx,
                "Exit the running command to use Helix mode".to_owned(),
                None,
            );
            return true;
        }
        false
    }

    fn enter_focused(ctx: &Context, engine: &mut Engine) -> bool {
        let entered = {
            let Some((pty, bounds)) = Self::focused_pane(engine) else {
                return false;
            };
            if pty.helix.borrow().is_some() || !pty.helix_eligible() {
                return false;
            }
            let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
            let total = sb.len();
            let visible = sb.alt_rows.load(Ordering::Acquire);
            let cols = sb.cols();
            if total == 0 || visible == 0 || cols == 0 {
                return false;
            }
            let reader = sb.reader.load(Ordering::Acquire).max(0) as usize;
            let viewport_start = total.saturating_sub(visible).saturating_sub(reader);
            let cursor = CursorRenderState::from_scrollback(&sb);
            let cursor_visible = cursor.visible
                && cursor.row >= viewport_start
                && cursor.row < viewport_start + visible;
            let row = if cursor_visible {
                cursor.row
            } else {
                viewport_start
            };
            let visual_col = if cursor_visible {
                let mut row_buf = vec![crate::term::scrollback::Cell::BLANK; cols];
                if sb.read_row(row, &mut row_buf).is_some() {
                    bidi::logical_to_visual(&row_buf, cursor.col)
                } else {
                    0
                }
            } else {
                0
            };
            drop(sb);

            let mut sel = pty.selection.get();
            sel.active = false;
            pty.selection.set(sel);
            pty.is_selecting.set(false);
            pty.scroll_target.set(None);
            pty.scroll_accum.set(0.0);

            let state = {
                let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                HelixState::new(&sb, row, visual_col)
            };
            *pty.helix.borrow_mut() = Some(state);
            let _ = bounds;
            true
        };
        if entered {
            Self::hide_helix_menus(ctx, engine);
            ctx.window.request_redraw();
            true
        } else {
            false
        }
    }

    /// Moves the Helix cursor to a clicked cell, collapsing range selection.
    pub(crate) fn move_cursor_by_click(pty: &PtyHandle, row: usize, visual_col: usize) -> bool {
        let mut guard = pty.helix.borrow_mut();
        let Some(state) = guard.as_mut() else {
            return false;
        };
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        move_cursor_to_click(&sb, state, row, visual_col)
    }

    /// Current top row of the pane's visible scrollback viewport.
    pub(crate) fn scroll_viewport_start(pty: &PtyHandle) -> usize {
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let total = sb.len();
        let visible = sb.alt_rows.load(Ordering::Acquire);
        let max_reader = total.saturating_sub(visible);
        let reader = sb
            .reader
            .load(Ordering::Acquire)
            .clamp(0, i64::try_from(max_reader).unwrap_or(i64::MAX)) as usize;
        max_reader.saturating_sub(reader)
    }

    /// Keeps the Helix cursor visible after mouse-wheel scrolling by moving it
    /// with the viewport, matching PageDown/PageUp scroll semantics.
    pub(crate) fn sync_cursor_after_scroll(
        pty: &PtyHandle,
        previous_viewport_start: usize,
    ) -> bool {
        let mut guard = pty.helix.borrow_mut();
        let Some(state) = guard.as_mut() else {
            return false;
        };
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        keep_cursor_with_viewport_scroll(&sb, state, previous_viewport_start)
    }

    fn current_viewport_start(pty: &PtyHandle) -> (usize, usize) {
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let total = sb.len();
        let visible = sb.alt_rows.load(Ordering::Acquire);
        let reader = sb.reader.load(Ordering::Acquire).max(0) as usize;
        (
            total.saturating_sub(visible).saturating_sub(reader),
            visible,
        )
    }

    fn reset_scroll_to_prompt(pty: &PtyHandle) {
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        sb.reader.store(0, Ordering::Release);
        drop(sb);
        pty.scroll_target.set(None);
        pty.scroll_accum.set(0.0);
    }

    fn exit_focused(ctx: &Context, engine: &mut Engine) -> bool {
        let exited = {
            let Some((pty, _)) = Self::focused_pane(engine) else {
                return false;
            };
            Self::exit_pty(pty)
        };
        if exited {
            Self::hide_helix_menus(ctx, engine);
            ctx.window.request_redraw();
        }
        exited
    }

    fn exit_pty(pty: &PtyHandle) -> bool {
        let exited = if let Some(mut state) = pty.helix.borrow_mut().take() {
            state.clear_selection();
            state.search = Default::default();
            true
        } else {
            false
        };
        if exited {
            let mut sel = pty.selection.get();
            if sel.active {
                sel.active = false;
                pty.selection.set(sel);
            }
            pty.is_selecting.set(false);
            Self::reset_scroll_to_prompt(pty);
        }
        exited
    }

    fn hide_helix_menus(ctx: &Context, engine: &mut Engine) {
        Self::hide_menu_if(ctx, engine, |cache| {
            !matches!(
                cache,
                MenuCacheKey::Toast | MenuCacheKey::CloseConfirm | MenuCacheKey::CaptureDialog
            )
        });
    }

    /// Returns true when any visible/focused pane in the selected tab has an
    /// active Helix state (including the floating pane).
    pub(crate) fn has_any_helix(engine: &Engine) -> bool {
        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        if let Some(pane_state) = tab_bar.panes.get(&tab_bar.state.selected) {
            for stack in pane_state.stacks.values() {
                for pane in &stack.panes {
                    if pane
                        .pty
                        .as_ref()
                        .is_some_and(|pty| pty.helix.borrow().is_some())
                    {
                        return true;
                    }
                }
            }
        }
        engine
            .floating_pane_pty
            .as_ref()
            .is_some_and(|pty| pty.helix.borrow().is_some())
    }

    /// Exits Helix mode on every pane in the selected tab and the floating
    /// pane. Used before layout mutations that affect multiple panes.
    pub(crate) fn exit_all_helix(ctx: &Context, engine: &mut Engine) -> bool {
        let mut exited = false;
        {
            let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
            if let Some(pane_state) = tab_bar.panes.get(&tab_bar.state.selected) {
                for stack in pane_state.stacks.values() {
                    for pane in &stack.panes {
                        if let Some(pty) = pane.pty.as_ref() {
                            exited |= Self::exit_pty(pty);
                        }
                    }
                }
            }
            if let Some(pty) = engine.floating_pane_pty.as_ref() {
                exited |= Self::exit_pty(pty);
            }
        }
        if exited {
            Self::hide_helix_menus(ctx, engine);
            ctx.window.request_redraw();
        }
        exited
    }

    /// Handles `Action::Escape` (e.g. prefix-keymap Escape or custom bindings)
    /// using the same Helix transition rules as the plain Esc key.
    fn handle_escape_action(ctx: &Context, engine: &mut Engine) -> bool {
        let search_visible = Self::search_menu_visible(engine);
        let (exit, changed) = {
            let Some((pty, _)) = Self::focused_pane(engine) else {
                return false;
            };
            pty.scroll_target.set(None);
            pty.scroll_accum.set(0.0);
            let mut guard = pty.helix.borrow_mut();
            let Some(state) = guard.as_mut() else {
                return false;
            };
            Self::repair_hidden_search(state, search_visible);
            if state.search.open {
                let restored = state.search.pre_search.take().is_some_and(|snapshot| {
                    state.selection = snapshot.selection;
                    state.cursor = snapshot.cursor;
                    true
                });
                if restored {
                    Self::ensure_cursor_visible(pty, state);
                }
                state.search.open = false;
                (false, true)
            } else if state.mode == HelixMode::Select {
                state.mode = HelixMode::Normal;
                state.line_anchor_row = None;
                state.clear_pending();
                (false, true)
            } else {
                (true, true)
            }
        };
        if exit {
            Self::exit_focused(ctx, engine);
        } else if changed {
            Self::hide_helix_menus(ctx, engine);
            ctx.window.request_redraw();
        }
        true
    }

    fn open_search_action(ctx: &Context, engine: &mut Engine) -> bool {
        let search_visible = Self::search_menu_visible(engine);
        {
            let Some((pty, _)) = Self::focused_pane(engine) else {
                return false;
            };
            let mut guard = pty.helix.borrow_mut();
            let Some(state) = guard.as_mut() else {
                return false;
            };
            Self::repair_hidden_search(state, search_visible);
            if state.search.open {
                let _ = Self::step_search(pty, state, true, 1);
            } else {
                state.count = None;
                state.labels.clear();
                state.label_input.clear();
                state.pending = HelixPending::None;
                state.search.pre_search = Some(HelixSearchSnapshot {
                    selection: state.selection,
                    cursor: state.cursor,
                });
                state.search.origin_viewport_start = Self::current_viewport_start(pty).0;
                state.search.open = true;
                state.search.input.clear();
                state.search.matches.clear();
                state.search.current = None;
            }
        }
        Self::refresh_search_bar(ctx, engine);
        ctx.window.request_redraw();
        true
    }

    fn step_search_action(ctx: &Context, engine: &mut Engine, forward: bool) -> bool {
        let search_visible = Self::search_menu_visible(engine);
        let changed = {
            let Some((pty, _)) = Self::focused_pane(engine) else {
                return false;
            };
            let mut guard = pty.helix.borrow_mut();
            let Some(state) = guard.as_mut() else {
                return false;
            };
            Self::repair_hidden_search(state, search_visible);
            Self::step_search(pty, state, forward, 1)
        };
        if changed {
            let search_bar_open = {
                let menu = &engine.renderer.menu.pipeline.bindings.menu;
                menu.is_visible && menu.cache_key == MenuCacheKey::Search
            };
            if search_bar_open {
                Self::refresh_search_bar(ctx, engine);
            }
            ctx.window.request_redraw();
        }
        changed
    }

    fn clear_search_action(ctx: &Context, engine: &mut Engine) -> bool {
        let search_visible = Self::search_menu_visible(engine);
        let search_open = {
            let Some((pty, _)) = Self::focused_pane(engine) else {
                return false;
            };
            let mut guard = pty.helix.borrow_mut();
            let Some(state) = guard.as_mut() else {
                return false;
            };
            Self::repair_hidden_search(state, search_visible);
            state.search.open
        };
        if search_open {
            Self::handle_escape_action(ctx, engine)
        } else {
            false
        }
    }

    /// Handles an action while a pane is in Helix mode. Returns `Some(handled)`
    /// when the action should not run normally.
    pub(crate) fn guard_action(ctx: &Context, engine: &mut Engine, action: Action) -> Option<bool> {
        if matches!(action, Action::ToggleHelixMode) {
            return Some(Self::toggle(ctx, engine));
        }
        if matches!(action, Action::Paste) {
            if Self::is_active_focused(engine) {
                Self::exit_focused(ctx, engine);
            }
            // Exit Helix and let the paste action proceed.
            return None;
        }
        if Self::is_layout_exit_action(action) {
            if Self::has_any_helix(engine) {
                Self::exit_all_helix(ctx, engine);
            }
            // Layout mutations are allowed to proceed after Helix exits.
            return None;
        }
        if !Self::is_active_focused(engine) {
            return None;
        }
        match action {
            Action::Escape => Some(Self::handle_escape_action(ctx, engine)),
            Action::Copy => Some(Self::copy_focused(engine)),
            Action::Clear
            | Action::Reset
            | Action::SelectAll
            | Action::SelectDown
            | Action::SelectLeft
            | Action::SelectLineEnd
            | Action::SelectLineStart
            | Action::SelectPageDown
            | Action::SelectPageUp
            | Action::SelectRight
            | Action::SelectUp => Some(false),
            Action::Search => Some(Self::open_search_action(ctx, engine)),
            Action::SearchNext => Some(Self::step_search_action(ctx, engine, true)),
            Action::SearchPrevious => Some(Self::step_search_action(ctx, engine, false)),
            Action::SearchClear => Some(Self::clear_search_action(ctx, engine)),
            _ => None,
        }
    }

    fn selection_text(pty: &PtyHandle, selection: Selection) -> Option<String> {
        if !selection.active {
            return None;
        }
        let (sr, sc, er, ec) = selection.normalized();
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let extras = pty
            .extra_table
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let text = sb.selected_text_with_extras(sr, sc, er, ec, &extras);
        (!text.is_empty()).then_some(text)
    }

    fn copy_focused(engine: &Engine) -> bool {
        let Some((pty, _)) = Self::focused_pane(engine) else {
            return false;
        };
        let selection = pty
            .helix
            .borrow()
            .as_ref()
            .map(|state| state.selection)
            .unwrap_or_default();
        let Some(text) = Self::selection_text(pty, selection) else {
            return false;
        };
        let _ = clipboard::write_text(&text);
        true
    }

    pub(crate) fn sync_live_output(engine: &Engine) -> (bool, bool) {
        let focused_id = Self::focused_pane(engine).map(|(pty, _)| pty.pty_id.0);
        let mut exited = false;
        let mut hide_menus = false;
        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        for pane_state in tab_bar.panes.values() {
            for stack in pane_state.stacks.values() {
                for pane in &stack.panes {
                    if let Some(pty) = pane.pty.as_ref()
                        && Self::sync_live_output_for_pty(pty)
                    {
                        exited = true;
                        if focused_id == Some(pty.pty_id.0) {
                            hide_menus = true;
                        }
                    }
                }
            }
        }
        let fp_visible = engine
            .renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .is_visible;
        if let Some(pty) = engine.floating_pane_pty.as_ref() {
            if fp_visible {
                if Self::sync_live_output_for_pty(pty) {
                    exited = true;
                    if focused_id == Some(pty.pty_id.0) {
                        hide_menus = true;
                    }
                }
            } else if pty.helix.borrow().is_some() {
                Self::exit_pty(pty);
                exited = true;
            }
        }
        (exited, hide_menus)
    }

    /// Keeps Helix logical anchors attached to the same retained rows as
    /// output arrives or old rows are evicted. Viewport anchoring on append is
    /// already handled by `ScrollbackBuffer::anchor_reader_after_push`.
    fn sync_live_output_for_pty(pty: &PtyHandle) -> bool {
        let mut guard = pty.helix.borrow_mut();
        let Some(state) = guard.as_mut() else {
            return false;
        };
        let (total, cols, first_row, clear_gen, buf_ptr) = {
            let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
            let ptr = std::sync::Arc::as_ptr(&sb) as usize;
            (sb.len(), sb.cols(), sb.first_row(), sb.clear_gen(), ptr)
        };
        let structural_changed = (state.last_scrollback_ptr != 0
            && state.last_scrollback_ptr != buf_ptr)
            || state.last_cols != cols
            || state.last_clear_gen != clear_gen;
        if structural_changed {
            state.clear_selection();
            Self::reset_scroll_to_prompt(pty);
            *guard = None;
            return true;
        }
        state.last_scrollback_ptr = buf_ptr;
        if first_row != state.last_first_row {
            if first_row > state.last_first_row {
                Self::rebase_after_eviction(pty, state, first_row - state.last_first_row);
            }
            state.last_first_row = first_row;
        }
        if !pty.helix_eligible() || total == 0 {
            state.clear_selection();
            Self::reset_scroll_to_prompt(pty);
            *guard = None;
            return true;
        }
        Self::clamp_state_to_scrollback(state, total, cols);
        false
    }

    fn rebase_after_eviction(pty: &PtyHandle, state: &mut HelixState, evicted: usize) {
        let old_cursor_row = state.cursor.row;
        let cursor_evicted = evicted > old_cursor_row;
        let selection_evicted =
            evicted > state.selection.anchor_row || evicted > state.selection.extent_row;

        if let Some(snapshot) = state.search.pre_search.as_mut() {
            let cursor_lost = snapshot.cursor.row < evicted;
            let selection_lost = snapshot.selection.active
                && (snapshot.selection.anchor_row < evicted
                    || snapshot.selection.extent_row < evicted);
            if cursor_lost || selection_lost {
                state.search.pre_search = None;
            } else {
                snapshot.cursor.row -= evicted;
                snapshot.selection.anchor_row -= evicted;
                snapshot.selection.extent_row -= evicted;
            }
        }
        state.search.matches.clear();
        state.search.current = None;
        state.labels.clear();
        state.label_input.clear();

        if cursor_evicted || selection_evicted {
            let target_row = if cursor_evicted {
                0
            } else {
                old_cursor_row.saturating_sub(evicted)
            };
            let target_visual = if cursor_evicted {
                0
            } else {
                state.cursor.visual_col
            };
            let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
            state.place_cursor(&sb, target_row, target_visual, false);
            state.line_anchor_row = None;
        } else {
            state.cursor.row -= evicted;
            state.selection.anchor_row -= evicted;
            state.selection.extent_row -= evicted;
            if let Some(start) = state.line_anchor_row {
                state.line_anchor_row = Some(start.saturating_sub(evicted));
            }
        }
    }

    fn clamp_state_to_scrollback(state: &mut HelixState, total: usize, cols: usize) {
        let last_row = total.saturating_sub(1);
        state.cursor.row = state.cursor.row.min(last_row);
        state.selection.anchor_row = state.selection.anchor_row.min(last_row);
        state.selection.extent_row = state.selection.extent_row.min(last_row);
        if let Some(start) = state.line_anchor_row {
            state.line_anchor_row = Some(start.min(last_row));
        }
        if cols > 0 {
            let last_col = cols - 1;
            state.selection.anchor_col = state.selection.anchor_col.min(last_col);
            state.selection.extent_col = state.selection.extent_col.min(last_col);
            state.cursor.visual_col = state.cursor.visual_col.min(last_col);
        }
    }

    fn search_menu_visible(engine: &Engine) -> bool {
        let menu = &engine.renderer.menu.pipeline.bindings.menu;
        menu.is_visible && menu.cache_key == MenuCacheKey::Search
    }

    fn repair_hidden_search(state: &mut HelixState, search_visible: bool) {
        if state.search.open && !search_visible {
            state.search.open = false;
            state.search.pre_search = None;
        }
    }

    /// Handles a key press while the focused pane is in Helix mode. Returns
    /// `None` for modified keys that should fall through to app shortcuts.
    pub(crate) fn handle_key(
        ctx: &Context,
        engine: &mut Engine,
        key: KeyCode,
        event: &KeyEvent,
    ) -> Option<bool> {
        if !matches!(event.state, winit::event::ElementState::Pressed) {
            return None;
        }

        let outcome = {
            let (pty, _) = Self::focused_pane(engine)?;
            if pty.helix.borrow().is_none() {
                return None;
            }
            let search_menu_visible = Self::search_menu_visible(engine);
            let search_open = {
                let mut guard = pty.helix.borrow_mut();
                let state = guard.as_mut()?;
                // Do not keep capturing keys into a dismissed/replaced search bar.
                Self::repair_hidden_search(state, search_menu_visible);
                state.search.open
            };
            let has_pattern_modifiers = ctx
                .key_modifiers
                .intersects(ModifiersState::CONTROL | ModifiersState::META | ModifiersState::ALT);
            if has_pattern_modifiers && !search_open {
                return None;
            }
            if !pty.helix_eligible() {
                Self::exit_pty(pty);
                KeyOutcome {
                    dirty: true,
                    ui: UiAction::HideMenu,
                    exit: true,
                }
            } else {
                pty.scroll_target.set(None);
                pty.scroll_accum.set(0.0);
                if search_open {
                    let mut guard = pty.helix.borrow_mut();
                    let state = guard.as_mut()?;
                    Self::process_search_key(pty, state, key, event, ctx.key_modifiers)?
                } else {
                    Self::process_key(pty, key, event)
                }
            }
        };

        if outcome.exit {
            Self::hide_helix_menus(ctx, engine);
        }
        match outcome.ui {
            UiAction::None => {},
            UiAction::HideMenu => {
                Self::hide_helix_menus(ctx, engine);
            },
            UiAction::RefreshSearch => {
                Self::refresh_search_bar(ctx, engine);
            },
            UiAction::OpenShortcuts => {
                Self::open_shortcuts(ctx, engine);
            },
        }
        if outcome.dirty {
            ctx.window.request_redraw();
        }
        Some(outcome.dirty)
    }

    fn process_key(pty: &PtyHandle, key: KeyCode, event: &KeyEvent) -> KeyOutcome {
        let mut guard = pty.helix.borrow_mut();
        let Some(state) = guard.as_mut() else {
            return KeyOutcome::default();
        };

        // Pending gw jump-label input.
        if !state.labels.is_empty() {
            return Self::process_label_key(pty, state, key, event);
        }

        // Pending multi-key commands.
        match state.pending.clone() {
            HelixPending::Goto => {
                let outcome = Self::process_goto_key(pty, state, key, event);
                return outcome;
            },
            HelixPending::FindChar { direction, till } => {
                if key == KeyCode::Escape {
                    state.clear_pending();
                    return KeyOutcome {
                        dirty: true,
                        ..Default::default()
                    };
                }
                let Some(ch) = key_text_char(key, event) else {
                    state.clear_pending();
                    return KeyOutcome {
                        dirty: true,
                        ..Default::default()
                    };
                };
                let repeat = state.count.take().unwrap_or(1);
                state.pending = HelixPending::None;
                let changed = {
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                    find_char(&sb, state, direction, till, ch, repeat)
                };
                if changed {
                    Self::ensure_cursor_visible(pty, state);
                }
                return KeyOutcome {
                    dirty: changed,
                    ..Default::default()
                };
            },
            HelixPending::TextObjectMode => {
                match key_text_char(key, event) {
                    Some('i') => {
                        state.pending = HelixPending::TextObjectObject { around: false };
                    },
                    Some('a') => {
                        state.pending = HelixPending::TextObjectObject { around: true };
                    },
                    _ => state.clear_pending(),
                }
                return KeyOutcome {
                    dirty: true,
                    ..Default::default()
                };
            },
            HelixPending::TextObjectObject { around } => {
                if key == KeyCode::Escape {
                    state.clear_pending();
                    return KeyOutcome {
                        dirty: true,
                        ..Default::default()
                    };
                }
                let object = match key_text_char(key, event) {
                    Some('w') => Some(HelixTextObject::Word { long: false }),
                    Some('W') => Some(HelixTextObject::Word { long: true }),
                    Some('m') => Some(HelixTextObject::Matching),
                    Some(ch) if !ch.is_ascii_alphanumeric() && !ch.is_whitespace() => {
                        Some(HelixTextObject::Delimiter(ch))
                    },
                    _ => None,
                };
                state.pending = HelixPending::None;
                state.count = None;
                let changed = object.is_some_and(|object| {
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                    apply_text_object(&sb, state, around, object)
                });
                if changed {
                    Self::ensure_cursor_visible(pty, state);
                }
                return KeyOutcome {
                    dirty: changed,
                    ..Default::default()
                };
            },
            HelixPending::None => {},
        }

        // `%` is Shift+5 on physical keyboards; handle it before the numeric
        // count prefix so it selects all scrollback rather than starting a count.
        if key == KeyCode::Digit5 && event.text.as_deref() == Some("%") {
            let changed = {
                let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                select_all(&sb, state)
            };
            state.clear_pending();
            if changed {
                Self::ensure_cursor_visible(pty, state);
            }
            return KeyOutcome {
                dirty: changed,
                ..Default::default()
            };
        }

        // Numeric count prefix.
        if !event.repeat
            && event
                .text
                .as_deref()
                .is_none_or(|text| text.chars().all(|ch| ch.is_ascii_digit()))
            && let Some(digit) = key_digit(key)
        {
            if digit != 0 || state.count.is_some() {
                let next = state
                    .count
                    .unwrap_or(0)
                    .saturating_mul(10)
                    .saturating_add(digit)
                    .min(10_000);
                state.count = Some(next);
                return KeyOutcome {
                    dirty: true,
                    ..Default::default()
                };
            }
            if digit == 0 && state.count.is_none() {
                return KeyOutcome::default();
            }
        }

        if event.repeat
            && !matches!(
                key,
                KeyCode::ArrowLeft
                    | KeyCode::ArrowRight
                    | KeyCode::ArrowUp
                    | KeyCode::ArrowDown
                    | KeyCode::KeyH
                    | KeyCode::KeyJ
                    | KeyCode::KeyK
                    | KeyCode::KeyL
            )
        {
            return KeyOutcome::default();
        }

        let repeat = state.count.take().unwrap_or(1);
        match key {
            KeyCode::Escape => {
                if state.mode == HelixMode::Select {
                    state.mode = HelixMode::Normal;
                    state.line_anchor_row = None;
                    state.clear_pending();
                    KeyOutcome {
                        dirty: true,
                        ui: UiAction::HideMenu,
                        ..Default::default()
                    }
                } else {
                    state.clear_selection();
                    let mut sel = pty.selection.get();
                    if sel.active {
                        sel.active = false;
                        pty.selection.set(sel);
                    }
                    pty.is_selecting.set(false);
                    Self::reset_scroll_to_prompt(pty);
                    *guard = None;
                    KeyOutcome {
                        dirty: true,
                        ui: UiAction::HideMenu,
                        exit: true,
                    }
                }
            },
            KeyCode::F1 => KeyOutcome {
                dirty: true,
                ui: UiAction::OpenShortcuts,
                ..Default::default()
            },
            KeyCode::ArrowLeft | KeyCode::KeyH => Self::movement_outcome(pty, state, 0, -1, repeat),
            KeyCode::ArrowRight | KeyCode::KeyL => Self::movement_outcome(pty, state, 0, 1, repeat),
            KeyCode::ArrowUp | KeyCode::KeyK => Self::movement_outcome(pty, state, -1, 0, repeat),
            KeyCode::ArrowDown | KeyCode::KeyJ => Self::movement_outcome(pty, state, 1, 0, repeat),
            KeyCode::Slash => {
                state.count = None;
                state.search.pre_search = Some(HelixSearchSnapshot {
                    selection: state.selection,
                    cursor: state.cursor,
                });
                state.search.origin_viewport_start = Self::current_viewport_start(pty).0;
                state.search.open = true;
                state.search.input.clear();
                state.search.matches.clear();
                state.search.current = None;
                KeyOutcome {
                    dirty: true,
                    ui: UiAction::RefreshSearch,
                    ..Default::default()
                }
            },
            KeyCode::KeyN => {
                let forward = !event
                    .text
                    .as_deref()
                    .is_some_and(|text| text.chars().next().is_some_and(|ch| ch == 'N'));
                let changed = Self::step_search(pty, state, forward, repeat);
                KeyOutcome {
                    dirty: changed,
                    ..Default::default()
                }
            },
            KeyCode::PageDown | KeyCode::PageUp => {
                let changed = {
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                    page_scroll(&sb, state, key == KeyCode::PageDown, repeat)
                };
                if changed {
                    Self::ensure_cursor_visible(pty, state);
                }
                KeyOutcome {
                    dirty: changed,
                    ..Default::default()
                }
            },
            KeyCode::KeyW => {
                let long = event
                    .text
                    .as_deref()
                    .is_some_and(|text| text.starts_with('W'));
                Self::word_outcome(pty, state, HelixWordMotion::NextStart, repeat, long)
            },
            KeyCode::KeyE => {
                let long = event
                    .text
                    .as_deref()
                    .is_some_and(|text| text.starts_with('E'));
                Self::word_outcome(pty, state, HelixWordMotion::End, repeat, long)
            },
            KeyCode::KeyB => {
                let long = event
                    .text
                    .as_deref()
                    .is_some_and(|text| text.starts_with('B'));
                Self::word_outcome(pty, state, HelixWordMotion::PreviousStart, repeat, long)
            },
            KeyCode::KeyG => {
                state.pending = HelixPending::Goto;
                state.count = Some(repeat);
                KeyOutcome {
                    dirty: true,
                    ..Default::default()
                }
            },
            KeyCode::KeyF => {
                let direction = if event
                    .text
                    .as_deref()
                    .is_some_and(|text| text.starts_with('F'))
                {
                    -1
                } else {
                    1
                };
                state.pending = HelixPending::FindChar {
                    direction,
                    till: false,
                };
                state.count = Some(repeat);
                KeyOutcome {
                    dirty: true,
                    ..Default::default()
                }
            },
            KeyCode::KeyT => {
                let direction = if event
                    .text
                    .as_deref()
                    .is_some_and(|text| text.starts_with('T'))
                {
                    -1
                } else {
                    1
                };
                state.pending = HelixPending::FindChar {
                    direction,
                    till: true,
                };
                state.count = Some(repeat);
                KeyOutcome {
                    dirty: true,
                    ..Default::default()
                }
            },
            KeyCode::KeyX => {
                let changed = {
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                    select_lines(&sb, state, repeat)
                };
                if changed {
                    Self::ensure_cursor_visible(pty, state);
                }
                KeyOutcome {
                    dirty: changed,
                    ..Default::default()
                }
            },
            KeyCode::KeyV => {
                state.mode = match state.mode {
                    HelixMode::Normal => HelixMode::Select,
                    HelixMode::Select => HelixMode::Normal,
                };
                state.line_anchor_row = None;
                state.clear_pending();
                KeyOutcome {
                    dirty: true,
                    ..Default::default()
                }
            },
            KeyCode::KeyY => {
                let copied = Self::copy_state_selection(pty, state);
                KeyOutcome {
                    dirty: copied,
                    ..Default::default()
                }
            },
            KeyCode::Semicolon if event.text.as_deref() == Some(";") => {
                let changed = {
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                    collapse_selection(&sb, state)
                };
                KeyOutcome {
                    dirty: changed,
                    ..Default::default()
                }
            },
            KeyCode::Minus if event.text.as_deref() == Some("_") => {
                let changed = {
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                    trim_selection(&sb, state)
                };
                if changed {
                    Self::ensure_cursor_visible(pty, state);
                }
                KeyOutcome {
                    dirty: changed,
                    ..Default::default()
                }
            },
            KeyCode::KeyM => {
                state.pending = HelixPending::TextObjectMode;
                state.count = None;
                KeyOutcome {
                    dirty: true,
                    ..Default::default()
                }
            },
            _ => KeyOutcome {
                dirty: false,
                ..Default::default()
            },
        }
    }

    fn movement_outcome(
        pty: &PtyHandle,
        state: &mut HelixState,
        row_steps: isize,
        visual_steps: isize,
        repeat: usize,
    ) -> KeyOutcome {
        let changed = {
            let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
            move_cursor_steps(&sb, state, row_steps, visual_steps, repeat)
        };
        if changed {
            Self::ensure_cursor_visible(pty, state);
        }
        KeyOutcome {
            dirty: changed,
            ..Default::default()
        }
    }

    fn word_outcome(
        pty: &PtyHandle,
        state: &mut HelixState,
        motion: HelixWordMotion,
        repeat: usize,
        long: bool,
    ) -> KeyOutcome {
        let changed = {
            let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
            if long {
                move_word_long(&sb, state, motion, repeat)
            } else {
                move_word(&sb, state, motion, repeat)
            }
        };
        if changed {
            Self::ensure_cursor_visible(pty, state);
        }
        KeyOutcome {
            dirty: changed,
            ..Default::default()
        }
    }

    fn process_goto_key(
        pty: &PtyHandle,
        state: &mut HelixState,
        key: KeyCode,
        event: &KeyEvent,
    ) -> KeyOutcome {
        if key == KeyCode::Escape {
            state.clear_pending();
            return KeyOutcome {
                dirty: true,
                ..Default::default()
            };
        }
        let repeat = state.count.take().unwrap_or(1);
        state.pending = HelixPending::None;
        match key_text_char(key, event) {
            Some('h') => {
                let changed = {
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                    goto_row_boundary(&sb, state, false)
                };
                if changed {
                    Self::ensure_cursor_visible(pty, state);
                }
                KeyOutcome {
                    dirty: changed,
                    ..Default::default()
                }
            },
            Some('l') => {
                let changed = {
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                    goto_row_boundary(&sb, state, true)
                };
                if changed {
                    Self::ensure_cursor_visible(pty, state);
                }
                KeyOutcome {
                    dirty: changed,
                    ..Default::default()
                }
            },
            Some('g') => {
                let mut changed = false;
                let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                for _ in 0..repeat.max(1) {
                    changed |= goto_scroll_boundary(&sb, state, false);
                }
                drop(sb);
                if changed {
                    Self::ensure_cursor_visible(pty, state);
                }
                KeyOutcome {
                    dirty: changed,
                    ..Default::default()
                }
            },
            Some('e') => {
                let mut changed = false;
                let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                for _ in 0..repeat.max(1) {
                    changed |= goto_scroll_boundary(&sb, state, true);
                }
                drop(sb);
                if changed {
                    Self::ensure_cursor_visible(pty, state);
                }
                KeyOutcome {
                    dirty: changed,
                    ..Default::default()
                }
            },
            Some('w') => {
                let labels = {
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                    let total = sb.len();
                    let visible = sb.alt_rows.load(Ordering::Acquire);
                    let reader = sb.reader.load(Ordering::Acquire).max(0) as usize;
                    let viewport_start = total.saturating_sub(visible).saturating_sub(reader);
                    build_word_labels(&sb, viewport_start, visible)
                };
                state.count = None;
                state.label_input.clear();
                state.labels = labels;
                KeyOutcome {
                    dirty: true,
                    ..Default::default()
                }
            },
            _ => KeyOutcome {
                dirty: true,
                ..Default::default()
            },
        }
    }

    fn process_label_key(
        pty: &PtyHandle,
        state: &mut HelixState,
        key: KeyCode,
        event: &KeyEvent,
    ) -> KeyOutcome {
        if key == KeyCode::Escape {
            state.labels.clear();
            state.label_input.clear();
            state.count = None;
            return KeyOutcome {
                dirty: true,
                ..Default::default()
            };
        }
        let Some(ch) = key_text_char(key, event) else {
            return KeyOutcome {
                dirty: true,
                ..Default::default()
            };
        };
        let ch = ch.to_ascii_lowercase();
        if !ch.is_ascii_lowercase() {
            return KeyOutcome {
                dirty: true,
                ..Default::default()
            };
        }
        state.label_input.push(ch);
        let input = state.label_input.clone();
        if input.len() < 2 {
            let has_prefix = state
                .labels
                .iter()
                .any(|label| label.label.starts_with(&input));
            if !has_prefix {
                state.label_input.clear();
                state.labels.clear();
            }
            return KeyOutcome {
                dirty: true,
                ..Default::default()
            };
        }
        let chosen = state
            .labels
            .iter()
            .find(|label| label.label == input)
            .cloned();
        state.labels.clear();
        state.label_input.clear();
        let changed = chosen.is_some_and(|label| {
            let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
            apply_word_label(&sb, state, &label)
        });
        if changed {
            Self::ensure_cursor_visible(pty, state);
        }
        KeyOutcome {
            dirty: true,
            ..Default::default()
        }
    }

    fn process_search_key(
        pty: &PtyHandle,
        state: &mut HelixState,
        key: KeyCode,
        event: &KeyEvent,
        mods: ModifiersState,
    ) -> Option<KeyOutcome> {
        if key == KeyCode::KeyC
            && mods.alt_key()
            && !mods.control_key()
            && !mods.meta_key()
            && !mods.shift_key()
        {
            state.search.case_sensitive = !state.search.case_sensitive;
            Self::update_search(pty, state);
            return Some(KeyOutcome {
                dirty: true,
                ui: UiAction::RefreshSearch,
                ..Default::default()
            });
        }
        match key {
            KeyCode::Escape => {
                let restored = state.search.pre_search.take().is_some_and(|snapshot| {
                    state.selection = snapshot.selection;
                    state.cursor = snapshot.cursor;
                    true
                });
                if restored {
                    Self::ensure_cursor_visible(pty, state);
                }
                state.search.open = false;
                // Preserve input/case/matches so n/N can repeat the last query
                // after dismissing the find bar (matching prompt find behavior).
                Some(KeyOutcome {
                    dirty: true,
                    ui: UiAction::HideMenu,
                    ..Default::default()
                })
            },
            KeyCode::Enter | KeyCode::NumpadEnter => {
                state.search.open = false;
                state.search.pre_search = None;
                Some(KeyOutcome {
                    dirty: true,
                    ui: UiAction::HideMenu,
                    ..Default::default()
                })
            },
            _ => {
                let outcome = state
                    .search
                    .input
                    .handle_key(key, event.text.as_deref(), mods);
                match outcome {
                    TextInputOutcome::TextChanged => {
                        Self::update_search(pty, state);
                        Some(KeyOutcome {
                            dirty: true,
                            ui: UiAction::RefreshSearch,
                            ..Default::default()
                        })
                    },
                    TextInputOutcome::CursorChanged => Some(KeyOutcome {
                        dirty: true,
                        ui: UiAction::RefreshSearch,
                        ..Default::default()
                    }),
                    TextInputOutcome::Ignored => {
                        if mods.intersects(
                            ModifiersState::CONTROL | ModifiersState::META | ModifiersState::ALT,
                        ) {
                            // Let unhandled app shortcuts (Cmd+Q/T/W, prefix key,
                            // Alt+H, ...) reach the keymap instead of being
                            // swallowed by the open Helix search field.
                            None
                        } else {
                            Some(KeyOutcome {
                                dirty: true,
                                ..Default::default()
                            })
                        }
                    },
                }
            },
        }
    }

    fn update_search(pty: &PtyHandle, state: &mut HelixState) {
        let query = state.search.input.text().to_owned();
        let matches =
            SearchHandler::scan_scrollback_matches(pty, &query, state.search.case_sensitive);
        let selected_index =
            first_match_index_from_viewport(&matches, state.search.origin_viewport_start);
        let selected = selected_index.and_then(|idx| matches.get(idx).copied());
        state.search.matches = matches;
        state.search.current = selected_index;
        if let Some(span) = selected {
            let (viewport_start, visible) = Self::current_viewport_start(pty);
            let row = span.0;
            let center = row < viewport_start || row >= viewport_start.saturating_add(visible);
            Self::apply_search_match(pty, state, span, center);
        } else if let Some(snapshot) = state.search.pre_search.clone() {
            state.selection = snapshot.selection;
            state.cursor = snapshot.cursor;
            Self::ensure_cursor_visible(pty, state);
        }
    }

    fn step_search(pty: &PtyHandle, state: &mut HelixState, forward: bool, repeat: usize) -> bool {
        let query = state.search.input.text().to_owned();
        if query.is_empty() {
            return false;
        }
        let matches =
            SearchHandler::scan_scrollback_matches(pty, &query, state.search.case_sensitive);
        let len = matches.len();
        if len == 0 {
            state.search.matches = matches;
            state.search.current = None;
            return false;
        }
        let mut idx = state.search.current;
        for _ in 0..repeat.max(1) {
            idx = Some(match idx {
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
            });
        }
        let span = matches[idx.unwrap_or(0)];
        state.search.matches = matches;
        state.search.current = idx;
        Self::apply_search_match(pty, state, span, true)
    }

    fn apply_search_match(
        pty: &PtyHandle,
        state: &mut HelixState,
        span: (usize, usize, usize),
        center: bool,
    ) -> bool {
        let (row, start_col, end_col) = span;
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let changed = select_search_match(&sb, state, row, start_col, end_col);
        if center {
            let total = sb.len();
            let visible = sb.alt_rows.load(Ordering::Acquire);
            let max_reader = total.saturating_sub(visible) as i64;
            let target = total.saturating_sub(row).saturating_sub(visible / 2);
            let reader = (target as i64).clamp(0, max_reader);
            sb.reader.store(reader, Ordering::Release);
        }
        drop(sb);
        pty.scroll_target.set(None);
        pty.scroll_accum.set(0.0);
        changed
    }

    fn copy_state_selection(pty: &PtyHandle, state: &HelixState) -> bool {
        let Some(text) = Self::selection_text(pty, state.selection) else {
            return false;
        };
        let _ = clipboard::write_text(&text);
        true
    }

    fn ensure_cursor_visible(pty: &PtyHandle, state: &HelixState) {
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let total = sb.len();
        let visible = sb.alt_rows.load(Ordering::Acquire);
        if total > 0 && visible > 0 {
            let max_reader = total.saturating_sub(visible);
            let reader = sb.reader.load(Ordering::Acquire).max(0) as usize;
            let viewport_start = max_reader.saturating_sub(reader);
            let row = state.cursor.row.min(total - 1);
            let next_top = if row < viewport_start {
                Some(row)
            } else if row >= viewport_start.saturating_add(visible) {
                Some(
                    row.saturating_add(1)
                        .saturating_sub(visible)
                        .min(max_reader),
                )
            } else {
                None
            };
            if let Some(next_top) = next_top {
                let next_reader = max_reader.saturating_sub(next_top);
                sb.reader.store(next_reader as i64, Ordering::Release);
            }
        }
        drop(sb);
        pty.scroll_target.set(None);
        pty.scroll_accum.set(0.0);
    }

    fn refresh_search_bar(ctx: &Context, engine: &mut Engine) {
        let data = {
            let Some((pty, _)) = Self::focused_pane(engine) else {
                return;
            };
            let guard = pty.helix.borrow();
            let Some(state) = guard.as_ref() else {
                return;
            };
            if !state.search.open {
                return;
            }
            let st = &state.search;
            let badge = if st.input.is_empty() {
                String::new()
            } else if st.matches.is_empty() {
                "0/0".to_owned()
            } else {
                let idx = st.current.unwrap_or(0).min(st.matches.len() - 1);
                format!("{}/{}", idx + 1, st.matches.len())
            };
            SearchBarData {
                query: st.input.text().to_owned(),
                cursor: st.input.cursor(),
                selection: st.input.selection(),
                case_sensitive: st.case_sensitive,
                badge,
            }
        };
        let (pane_x, pane_y, pane_w, pane_h) = Self::focused_content_bounds(engine);
        let width = 340.0_f32.min((pane_w - 24.0).max(220.0));
        let items = vec![MenuItem::SearchInput {
            query: data.query,
            cursor: data.cursor,
            selection: data.selection,
            placeholder: "Find…".to_string(),
            badge: data.badge,
            case_sensitive: Some(data.case_sensitive),
        }];
        engine.search_cursor_epoch = std::time::Instant::now();
        let accent: [f32; 4] = (&ctx
            .config
            .pane
            .focused_color
            .to_color(ctx.config.theme(ctx.is_dark)))
            .into();
        let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
        menu.set_items(MenuCacheKey::Search, items).set_width(width);
        menu.cursor_visible = true;
        let menu_h = menu.height();
        let x = (pane_x + pane_w - width - 12.0).max(pane_x + 8.0);
        let badge_zone = HELIX_BADGE_HEIGHT + HELIX_SEARCH_GAP;
        let y = (pane_y + pane_h - menu_h - badge_zone).max(pane_y + 8.0);
        menu.show(ctx, x, y);
        let item_top = menu.y + crate::gui::widgets::MENU_PADDING;
        let item_bottom = menu.y + menu_h - crate::gui::widgets::MENU_PADDING;
        menu.uniform.button_bounds = menu.search_case_toggle_rect(item_top, item_bottom);
        menu.uniform.button_rgba = if data.case_sensitive {
            [accent[0], accent[1], accent[2], 0.28]
        } else {
            [0.0; 4]
        };
        engine.menu_render(ctx);
    }

    pub(crate) fn toggle_search_case(ctx: &Context, engine: &mut Engine) -> bool {
        let updated = {
            let Some((pty, _)) = Self::focused_pane(engine) else {
                return false;
            };
            let mut guard = pty.helix.borrow_mut();
            let Some(state) = guard.as_mut() else {
                return false;
            };
            if !state.search.open {
                return false;
            }
            state.search.case_sensitive = !state.search.case_sensitive;
            Self::update_search(pty, state);
            true
        };
        if updated {
            Self::refresh_search_bar(ctx, engine);
            ctx.window.request_redraw();
        }
        updated
    }

    fn focused_content_bounds(engine: &Engine) -> PaneBounds {
        let Some((_, fallback)) = Self::focused_pane(engine) else {
            return (0.0, 0.0, 0.0, 0.0);
        };
        let fp_visible = engine
            .renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .is_visible;
        if fp_visible && engine.floating_pane_pty.is_some() {
            return fallback;
        }
        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        let Some(pane_state) = tab_bar.panes.get(&tab_bar.state.selected) else {
            return fallback;
        };
        pane_state
            .stack_content_rect(pane_state.focused)
            .map(|rect| (rect.x, rect.y, rect.w, rect.h))
            .unwrap_or(fallback)
    }

    fn open_shortcuts(ctx: &Context, engine: &mut Engine) {
        let items = helix_shortcut_items();
        let width = HELIX_DIALOG_WIDTH
            .min(ctx.screen.logical_width() - 48.0)
            .max(340.0);
        let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
        menu.set_items(MenuCacheKey::HelixShortcuts, items)
            .set_width(width);
        let x = (ctx.screen.logical_width() - width) * 0.5;
        let max_h = (ctx.screen.logical_height() * 0.74)
            .clamp(240.0, 620.0)
            .min((ctx.screen.logical_height() - 32.0).max(160.0));
        let vis_h = menu.height().min(max_h);
        let y = ((ctx.screen.logical_height() - vis_h) * 0.42).max(48.0);
        menu.show(ctx, x, y);
        engine.menu_render(ctx);
    }

    fn hide_menu_if(
        ctx: &Context,
        engine: &mut Engine,
        predicate: impl FnOnce(MenuCacheKey) -> bool,
    ) {
        let should_hide = {
            let menu = &engine.renderer.menu.pipeline.bindings.menu;
            menu.is_visible && predicate(menu.cache_key)
        };
        if should_hide {
            engine.renderer.menu.pipeline.bindings.menu.hide();
            engine.menu_render(ctx);
        }
    }
}

fn key_digit(key: KeyCode) -> Option<usize> {
    match key {
        KeyCode::Digit0 | KeyCode::Numpad0 => Some(0),
        KeyCode::Digit1 | KeyCode::Numpad1 => Some(1),
        KeyCode::Digit2 | KeyCode::Numpad2 => Some(2),
        KeyCode::Digit3 | KeyCode::Numpad3 => Some(3),
        KeyCode::Digit4 | KeyCode::Numpad4 => Some(4),
        KeyCode::Digit5 | KeyCode::Numpad5 => Some(5),
        KeyCode::Digit6 | KeyCode::Numpad6 => Some(6),
        KeyCode::Digit7 | KeyCode::Numpad7 => Some(7),
        KeyCode::Digit8 | KeyCode::Numpad8 => Some(8),
        KeyCode::Digit9 | KeyCode::Numpad9 => Some(9),
        _ => None,
    }
}

fn key_text_char(key: KeyCode, event: &KeyEvent) -> Option<char> {
    if let Some(text) = event.text.as_deref() {
        let mut chars = text.chars().filter(|c| !c.is_control());
        if let Some(ch) = chars.next() {
            return Some(ch);
        }
    }
    match key {
        KeyCode::KeyA => Some('a'),
        KeyCode::KeyB => Some('b'),
        KeyCode::KeyC => Some('c'),
        KeyCode::KeyD => Some('d'),
        KeyCode::KeyE => Some('e'),
        KeyCode::KeyF => Some('f'),
        KeyCode::KeyG => Some('g'),
        KeyCode::KeyH => Some('h'),
        KeyCode::KeyI => Some('i'),
        KeyCode::KeyJ => Some('j'),
        KeyCode::KeyK => Some('k'),
        KeyCode::KeyL => Some('l'),
        KeyCode::KeyM => Some('m'),
        KeyCode::KeyN => Some('n'),
        KeyCode::KeyO => Some('o'),
        KeyCode::KeyP => Some('p'),
        KeyCode::KeyQ => Some('q'),
        KeyCode::KeyR => Some('r'),
        KeyCode::KeyS => Some('s'),
        KeyCode::KeyT => Some('t'),
        KeyCode::KeyU => Some('u'),
        KeyCode::KeyV => Some('v'),
        KeyCode::KeyW => Some('w'),
        KeyCode::KeyX => Some('x'),
        KeyCode::KeyY => Some('y'),
        KeyCode::KeyZ => Some('z'),
        KeyCode::Space => Some(' '),
        KeyCode::Slash => Some('/'),
        KeyCode::Backslash => Some('\\'),
        KeyCode::Quote => Some('\''),
        KeyCode::BracketLeft => Some('['),
        KeyCode::BracketRight => Some(']'),
        KeyCode::Digit0 => Some('0'),
        KeyCode::Digit1 => Some('1'),
        KeyCode::Digit2 => Some('2'),
        KeyCode::Digit3 => Some('3'),
        KeyCode::Digit4 => Some('4'),
        KeyCode::Digit5 => Some('5'),
        KeyCode::Digit6 => Some('6'),
        KeyCode::Digit7 => Some('7'),
        KeyCode::Digit8 => Some('8'),
        KeyCode::Digit9 => Some('9'),
        _ => None,
    }
}

fn helix_shortcut_items() -> Vec<MenuItem> {
    let info = ShortcutTarget::Info;
    let row = |label: &str, keys: &str| MenuItem::Shortcut {
        target: info,
        label: label.to_owned(),
        keys: keys.to_owned(),
        selected: false,
    };
    let header = |text: &str| MenuItem::SectionHeader {
        text: text.to_owned(),
    };
    vec![
        header("Modes"),
        row("Toggle Helix mode", "Alt+H"),
        row("Exit to prompt", "Esc"),
        row("Toggle select mode", "v"),
        row("Show Helix shortcuts", "F1"),
        header("Movement"),
        row("Move cursor", "h j k l"),
        row("Move cursor with arrows", "← ↓ ↑ →"),
        row("Next word / end / previous word", "w e b"),
        row("Next WORD / end / previous WORD", "W E B"),
        row("Row start / end", "g h  g l"),
        row("Scrollback start / end", "g g  g e"),
        row("Scroll half-page down / up", "PgDn  PgUp"),
        row("Repeat action N times", "count action"),
        header("Selection & text objects"),
        row("Select line (repeat grows)", "x"),
        row("Select all scrollback", "%"),
        row("Collapse selection to cursor", ";"),
        row("Trim selection whitespace", "_"),
        row("Find / till char forward", "f<char>  t<char>"),
        row("Find / till char backward", "F<char>  T<char>"),
        row("Jump to word label", "g w"),
        row("Word / WORD text objects", "miw  miW  maw  maW"),
        row(
            "Delimiter / matching objects",
            "mi<char>  ma<char>  mim  mam",
        ),
        header("Search & clipboard"),
        row("Search scrollback", "/"),
        row("Next / previous match", "n  N"),
        row("Copy selection", "y"),
    ]
}
