use std::sync::atomic::Ordering;

use crate::{
    gui::{
        Context,
        render::{Engine, operators::MenuOperator},
        widgets::{FLOATING_PANE_TOP_BAR_HEIGHT, MenuCacheKey, MenuItem},
    },
    term::pty::{PtyHandle, Selection, SelectionMode},
};

/// Logical rectangle `(x, y, width, height)` for a pane.
pub type PaneBounds = (f32, f32, f32, f32);

/// Handles per-pane isolated scrollback search and its floating find bar.
pub struct SearchHandler;

impl SearchHandler {
    /// Returns the focused pane's PTY and logical bounds `(x, y, w, h)`.
    /// Prioritizes the floating pane when visible; ignores broadcast mode so
    /// search always targets the single focused pane.
    pub(crate) fn focused_pane_pty_and_bounds(engine: &Engine) -> Option<(&PtyHandle, PaneBounds)> {
        let fp = &engine
            .renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane;
        if fp.is_visible
            && let Some(ref pty) = engine.floating_pane_pty
        {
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
    pub(crate) fn is_shell_screen(pty: &PtyHandle) -> bool {
        !pty.scrollback
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .is_alt
            .load(Ordering::Acquire)
    }

    /// Scans `pty`'s scrollback buffer for occurrences of `query`.
    pub(crate) fn scan_scrollback_matches(
        pty: &PtyHandle,
        query: &str,
        case_sensitive: bool,
    ) -> Vec<(usize, usize, usize)> {
        let needle: Vec<char> = if case_sensitive {
            query.chars().collect()
        } else {
            query.to_lowercase().chars().collect()
        };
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
                if case_sensitive {
                    chars.push((ch, col));
                } else {
                    for lc in ch.to_lowercase() {
                        chars.push((lc, col));
                    }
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
    fn apply_match(pty: &PtyHandle, match_span: Option<(usize, usize, usize)>) {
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
    pub(crate) fn refresh_bar(ctx: &Context, engine: &mut Engine) {
        let Some((bounds, query, cursor, selection, case_sensitive, badge)) =
            Self::focused_pane_pty_and_bounds(engine).map(|(pty, bounds)| {
                let st = pty.search.borrow();
                let badge = if st.input.is_empty() {
                    String::new()
                } else if st.matches.is_empty() {
                    "0/0".to_string()
                } else {
                    let idx = st.current.unwrap_or(0).min(st.matches.len() - 1);
                    format!("{}/{}", idx + 1, st.matches.len())
                };
                (
                    bounds,
                    st.input.text().to_owned(),
                    st.input.cursor(),
                    st.input.selection(),
                    st.case_sensitive,
                    badge,
                )
            })
        else {
            return;
        };

        let (pane_x, pane_y, pane_w, pane_h) = bounds;
        let width = 340.0_f32.min((pane_w - 24.0).max(220.0));
        let items = vec![MenuItem::SearchInput {
            query,
            cursor,
            selection,
            placeholder: "Find…".to_string(),
            badge,
            case_sensitive: Some(case_sensitive),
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
        let y = (pane_y + pane_h - menu_h - 12.0).max(pane_y + 8.0);
        menu.show(ctx, x, y);
        let item_top = menu.y + crate::gui::widgets::MENU_PADDING;
        let item_bottom = menu.y + menu_h - crate::gui::widgets::MENU_PADDING;
        menu.uniform.button_bounds = menu.search_case_toggle_rect(item_top, item_bottom);
        menu.uniform.button_rgba = if case_sensitive {
            [accent[0], accent[1], accent[2], 0.28]
        } else {
            [0.0; 4]
        };
        engine.menu_render(ctx);
        ctx.window.request_redraw();
    }

    /// Toggles case sensitivity on the focused pane's search and re-runs search.
    pub(crate) fn toggle_case(ctx: &Context, engine: &mut Engine) -> bool {
        let Some((pty, _)) = Self::focused_pane_pty_and_bounds(engine) else {
            return false;
        };
        if !Self::is_shell_screen(pty) {
            return false;
        }
        {
            let mut st = pty.search.borrow_mut();
            st.case_sensitive = !st.case_sensitive;
        }
        Self::update_query(ctx, engine);
        true
    }

    /// Opens the search bar for the focused shell pane, or jumps to the next
    /// match if the bar is already open.
    pub(crate) fn open_or_next(ctx: &Context, engine: &mut Engine) -> bool {
        let Some((pty, _)) = Self::focused_pane_pty_and_bounds(engine) else {
            return false;
        };
        if !Self::is_shell_screen(pty) {
            return false;
        }
        let already_open = {
            let menu = &engine.renderer.menu.pipeline.bindings.menu;
            menu.is_visible && menu.cache_key == MenuCacheKey::Search
        };
        if already_open {
            return Self::step(ctx, engine, true);
        }
        Self::update_query(ctx, engine);
        true
    }

    /// Re-runs search for the focused pane's current query, selects the latest
    /// match (if any), and updates the floating search bar.
    pub(crate) fn update_query(ctx: &Context, engine: &mut Engine) {
        let Some((pty, _)) = Self::focused_pane_pty_and_bounds(engine) else {
            return;
        };
        if !Self::is_shell_screen(pty) {
            engine.escape(ctx);
            return;
        }
        let (query, case_sensitive) = {
            let st = pty.search.borrow();
            (st.input.text().to_owned(), st.case_sensitive)
        };
        let matches = Self::scan_scrollback_matches(pty, &query, case_sensitive);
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
        Self::apply_match(pty, selected);
        Self::refresh_bar(ctx, engine);
    }

    /// Moves to the next (`forward = true`) or previous (`forward = false`)
    /// match in the focused pane's isolated search state. Works even after
    /// `SearchClear` or shell `<Enter>` using the pane's last search query.
    pub(crate) fn step(ctx: &Context, engine: &mut Engine, forward: bool) -> bool {
        let Some((pty, _)) = Self::focused_pane_pty_and_bounds(engine) else {
            return false;
        };
        if !Self::is_shell_screen(pty) {
            return false;
        }
        let (query, case_sensitive) = {
            let st = pty.search.borrow();
            (st.input.text().to_owned(), st.case_sensitive)
        };
        if query.is_empty() {
            return false;
        }
        let matches = Self::scan_scrollback_matches(pty, &query, case_sensitive);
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
        Self::apply_match(pty, selected);
        let search_bar_open = {
            let menu = &engine.renderer.menu.pipeline.bindings.menu;
            menu.is_visible && menu.cache_key == MenuCacheKey::Search
        };
        if search_bar_open {
            Self::refresh_bar(ctx, engine);
        } else {
            ctx.window.request_redraw();
        }
        true
    }

    /// Clears the search highlight/selection on the focused pane while
    /// preserving the pane's last query and match index so `SearchNext` and
    /// `SearchPrevious` continue to work.
    pub(crate) fn clear(ctx: &Context, engine: &mut Engine, close_bar: bool) -> bool {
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
}
