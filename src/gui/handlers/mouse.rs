#[cfg(any(target_os = "macos", test))]
use std::path::Path;
#[cfg(any(target_os = "macos", test))]
use std::path::PathBuf;
use std::{
    collections::BTreeMap,
    env,
    process::Command,
    sync::{Mutex, atomic::Ordering},
    time::{Duration, Instant},
};

use cursor_icon::CursorIcon;
use navix_pty::PtyId;
use tracing::error;
use winit::{
    dpi::PhysicalPosition,
    event::{ButtonSource, ElementState, MouseButton},
    event_loop::ActiveEventLoop,
    keyboard::ModifiersState,
};

#[cfg(target_os = "macos")]
use crate::gui::native_menu;
#[cfg(target_os = "macos")]
use crate::manifest::ContextMenuStyle;
use crate::{
    gui::{
        Context, OverflowProfile,
        handlers::{
            Action, ActionHandler, CloseHandler, HelixController, HitObject, ScreenshotHandler,
            SearchHandler, ShortcutsHandler, close_window,
        },
        render::{
            Engine, ToastAction,
            components::term::HoveredUrl,
            operators::{FloatingPaneOperator, MenuOperator, PaneOperator, TabOperator},
        },
        session,
        uniforms::TOOLBAR_HEIGHT,
        widgets::{
            FLOATING_PANE_TOP_BAR_HEIGHT, MENU_ITEM_HEIGHT, MENU_PADDING, MenuCacheKey, MenuItem,
            MenuStepperKind, PANE_BORDER_HIT_AREA, TABS_LEFT_INSET_SHOW_BUTTONS, stepped_font_size,
            stepped_scale_factor,
        },
    },
    manifest::TabBarPosition,
    term::{
        KeyboardEncoder, bidi,
        pty::{PtyHandle, Selection, SelectionMode},
        scrollback::{Cell, ScrollbackBuffer, WIDE_CONT},
        url,
    },
    utils::clipboard,
};

/// Physical-pixel-aligned viewport geometry for a terminal pane (tiled or floating).
#[derive(Clone, Copy, Debug)]
pub(crate) struct PaneViewportMetrics {
    pub content_x: f32,
    pub content_y: f32,
    pub padding: f32,
    pub scale: f32,
    pub glyph_w: f32,
    pub glyph_h: f32,
}

impl PaneViewportMetrics {
    #[inline]
    pub(crate) fn inner_origin_px(&self) -> (f32, f32) {
        (
            (self.content_x * self.scale + self.padding * self.scale).round(),
            (self.content_y * self.scale + self.padding * self.scale).round(),
        )
    }

    #[inline]
    pub(crate) fn glyph_px(&self) -> (f32, f32) {
        (
            (self.glyph_w * self.scale).round().max(1.0),
            (self.glyph_h * self.scale).round().max(1.0),
        )
    }

    /// Converts a logical pointer coordinate into `(visual_col, forward_visual_col, logical_row)`
    /// using the exact same physical-pixel origin, glyph pitch, alt-screen reader override,
    /// and sub-pixel scroll offset as `TermRenderer::render`.
    ///
    /// - `visual_col` uses `floor(x / glyph_w)` (exact hovered cell, used for anchors, word
    ///   selection, and backward extension).
    /// - `forward_visual_col` snaps to the nearest cell boundary `round(x / glyph_w) - 1` so
    ///   placing an I-beam cursor between two characters (e.g. between `'a'` and `'r'` in `"Star"`)
    ///   when extending forward selects up to `'a'` instead of including `'r'`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn hit_test_logical_cell_bounds(
        &self,
        mouse_logical_x: f32,
        mouse_logical_y: f32,
        cols: usize,
        visible_rows: usize,
        total_rows: usize,
        reader: usize,
        scroll_accum: f32,
        is_alt: bool,
    ) -> (usize, usize, usize) {
        if cols == 0 || visible_rows == 0 || total_rows == 0 {
            return (0, 0, 0);
        }
        let (inner_x_px, inner_y_px) = self.inner_origin_px();
        let (glyph_w_px, glyph_h_px) = self.glyph_px();
        let effective_reader = if is_alt {
            0
        } else {
            reader.min(total_rows.saturating_sub(visible_rows))
        };
        let viewport_start = total_rows
            .saturating_sub(visible_rows)
            .saturating_sub(effective_reader);
        let subpixel_y_px = if is_alt {
            0.0
        } else {
            (scroll_accum.clamp(0.0, 0.9999) * glyph_h_px).round()
        };
        let rel_x_px = mouse_logical_x * self.scale - inner_x_px;
        let rel_y_px = mouse_logical_y * self.scale - inner_y_px - subpixel_y_px;
        let frac_col = rel_x_px / glyph_w_px;
        let visual_col = (frac_col.floor().max(0.0) as usize).min(cols.saturating_sub(1));
        let forward_visual_col = (frac_col.round().max(0.0) as usize)
            .saturating_sub(1)
            .min(cols.saturating_sub(1));
        let min_row_offset: f32 = if subpixel_y_px > 0.0 && viewport_start > 0 {
            -1.0
        } else {
            0.0
        };
        let max_row_offset = visible_rows.saturating_sub(1) as f32;
        let row_offset = (rel_y_px / glyph_h_px)
            .floor()
            .clamp(min_row_offset, max_row_offset) as isize;
        let logical_row = (viewport_start as isize + row_offset)
            .clamp(0, total_rows.saturating_sub(1) as isize) as usize;
        (visual_col, forward_visual_col, logical_row)
    }

    /// Converts a logical pointer coordinate into `(visual_col, logical_row)` using
    /// the exact same physical-pixel origin, glyph pitch, alt-screen reader override,
    /// and sub-pixel scroll offset as `TermRenderer::render`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn hit_test_logical_cell(
        &self,
        mouse_logical_x: f32,
        mouse_logical_y: f32,
        cols: usize,
        visible_rows: usize,
        total_rows: usize,
        reader: usize,
        scroll_accum: f32,
        is_alt: bool,
    ) -> (usize, usize) {
        let (visual_col, _, logical_row) = self.hit_test_logical_cell_bounds(
            mouse_logical_x,
            mouse_logical_y,
            cols,
            visible_rows,
            total_rows,
            reader,
            scroll_accum,
            is_alt,
        );
        (visual_col, logical_row)
    }
}

/// Returns the pane/PTY that currently owns a selection drag plus its viewport
/// geometry so drag updates use the exact same physical-pixel metrics as rendering.
fn selection_geometry<'a>(
    ctx: &Context,
    engine: &'a Engine,
) -> Option<(&'a PtyHandle, PaneViewportMetrics)> {
    // Floating pane selection takes priority while it is being dragged.
    if let Some(fp_pty) = engine.floating_pane_pty()
        && fp_pty.is_selecting.get()
    {
        let fp = &engine
            .renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane;
        if fp.is_visible {
            return Some((
                fp_pty,
                PaneViewportMetrics {
                    content_x: fp.x,
                    content_y: fp.y + FLOATING_PANE_TOP_BAR_HEIGHT,
                    padding: ctx.config.pane.padding,
                    scale: ctx.screen.scale_factor,
                    glyph_w: ctx.glyph_size.0.max(1.0),
                    glyph_h: ctx.glyph_size.1.max(1.0),
                },
            ));
        }
    }

    let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
    let pane_state = tab_bar.panes.get(&tab_bar.state.selected)?;
    let stack = pane_state.stacks.get(&pane_state.focused)?;
    let pane = stack.panes.get(stack.active)?;
    let pty = pane.pty.as_ref()?;
    if !pty.is_selecting.get() {
        return None;
    }
    let content = pane_state
        .stack_content_rect(pane_state.focused)
        .unwrap_or(stack.bounds);
    Some((
        pty,
        PaneViewportMetrics {
            content_x: content.x,
            content_y: content.y,
            padding: pane_state.padding(),
            scale: ctx.screen.scale_factor,
            glyph_w: ctx.glyph_size.0.max(1.0),
            glyph_h: ctx.glyph_size.1.max(1.0),
        },
    ))
}

/// Computes `(lines_per_step, step_interval)` for selection drag auto-scroll
/// based on how far (in logical pixels) the pointer is beyond the pane edge,
/// scaled by the configured `scroll_speed` multiplier.
#[inline]
fn autoscroll_pace(distance: f32, cell_h: f32, scroll_speed: f32) -> (i64, Duration) {
    let cells_past = distance / cell_h.max(1.0);
    let (base_lines, base_ms): (f32, f32) = if cells_past < 0.5 {
        (1.0, 45.0)
    } else if cells_past < 2.0 {
        (1.0, 28.0)
    } else if cells_past < 5.0 {
        (2.0, 30.0)
    } else {
        (4.0, 25.0)
    };
    let speed = scroll_speed.clamp(0.1, 10.0);
    let lines_per_sec = (base_lines / (base_ms / 1000.0)) * speed;
    if lines_per_sec <= 62.5 {
        let ms = (1000.0 / lines_per_sec).round().clamp(16.0, 1000.0) as u64;
        (1, Duration::from_millis(ms))
    } else {
        let lines = (lines_per_sec * 0.025).round().max(1.0) as i64;
        (lines, Duration::from_millis(25))
    }
}

/// Extends the active selection to the cursor position, clamping to the pane
/// and time-throttled auto-scrolling when the pointer reaches the top/bottom
/// edge (or leaves the pane vertically).
///
/// When `allow_scroll` is `false` (on high-frequency `CursorMoved` events),
/// only the selection endpoint is updated; if the pointer is in an auto-scroll
/// edge zone, returns `true` so the caller requests a redraw and lets the
/// time-gated `selection_autoscroll_tick` drive smooth scrolling.
fn extend_selection_drag(
    ctx: &Context,
    engine: &Engine,
    mouse_x: f32,
    mouse_y: f32,
    allow_scroll: bool,
) -> bool {
    let Some((pty, metrics)) = selection_geometry(ctx, engine) else {
        return false;
    };

    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
    let visible = sb.alt_rows.load(Ordering::Acquire);
    if visible == 0 {
        return false;
    }
    let cols = sb.cols();
    let total = sb.len();
    let is_alt = sb.is_alt.load(Ordering::Acquire);
    let reader = if is_alt {
        0
    } else {
        sb.reader.load(Ordering::Acquire).max(0)
    };
    let max_reader = total.saturating_sub(visible) as i64;
    let (_, inner_y_px) = metrics.inner_origin_px();
    let (_, glyph_h_px) = metrics.glyph_px();
    let inner_y = inner_y_px / metrics.scale;
    let cell_h = glyph_h_px / metrics.scale;
    let grid_bottom = inner_y + visible as f32 * cell_h;

    // Determine whether the pointer is in the top or bottom auto-scroll edge zone.
    let edge_scroll: Option<(i64, f32)> = if !is_alt {
        if mouse_y < inner_y + cell_h * 0.5 && reader < max_reader {
            Some((1, (inner_y - mouse_y).max(0.0)))
        } else if mouse_y > grid_bottom - cell_h * 0.5 && reader > 0 {
            Some((-1, (mouse_y - grid_bottom).max(0.0)))
        } else {
            None
        }
    } else {
        None
    };

    let mut new_reader = reader;
    let mut keep_ticking = false;
    if let Some((dir, distance)) = edge_scroll {
        keep_ticking = true;
        if allow_scroll {
            let (lines, interval) =
                autoscroll_pace(distance, cell_h, ctx.config.terminal.scroll_speed);
            let now = Instant::now();
            let ready = engine
                .selection_autoscroll_last
                .get()
                .is_none_or(|prev| now.duration_since(prev) >= interval);
            if ready {
                engine.selection_autoscroll_last.set(Some(now));
                new_reader = (reader + dir * lines).clamp(0, max_reader);
            }
        }
    } else {
        engine.selection_autoscroll_last.set(None);
    }

    let scrolled = new_reader != reader;
    if scrolled {
        sb.reader.store(new_reader, Ordering::Release);
    }

    let (visual_col, forward_visual_col, logical_row) = metrics.hit_test_logical_cell_bounds(
        mouse_x,
        mouse_y,
        cols,
        visible,
        total,
        new_reader.max(0) as usize,
        pty.scroll_accum.get(),
        is_alt,
    );
    let logical_col = visual_to_logical_col(&sb, logical_row, visual_col);
    let forward_logical_col = visual_to_logical_col(&sb, logical_row, forward_visual_col);

    let mut sel = pty.selection.get();
    let (target_col, target_row) = match sel.mode {
        SelectionMode::Line => {
            if logical_row < sel.anchor_row {
                sel.anchor_col = cols.saturating_sub(1);
                (0, logical_row)
            } else {
                sel.anchor_col = 0;
                (cols.saturating_sub(1), logical_row)
            }
        },
        SelectionMode::Word { start_col, end_col } => {
            let mut row_buf = vec![Cell::BLANK; cols];
            if sb.read_row(logical_row, &mut row_buf).is_some() {
                let (ws, we) = word_bounds_at(&row_buf, logical_col);
                if logical_row < sel.anchor_row
                    || (logical_row == sel.anchor_row && logical_col < start_col)
                {
                    sel.anchor_col = end_col;
                    (ws, logical_row)
                } else {
                    sel.anchor_col = start_col;
                    (we, logical_row)
                }
            } else {
                (logical_col, logical_row)
            }
        },
        SelectionMode::Char => {
            if logical_row > sel.anchor_row {
                (forward_logical_col, logical_row)
            } else if logical_row == sel.anchor_row && logical_col >= sel.anchor_col {
                (forward_logical_col.max(sel.anchor_col), logical_row)
            } else {
                (logical_col, logical_row)
            }
        },
    };
    drop(sb);

    let changed = sel.extent_row != target_row || sel.extent_col != target_col;
    sel.extent_row = target_row;
    sel.extent_col = target_col;
    if !sel.active && (sel.extent_row != sel.anchor_row || sel.extent_col != sel.anchor_col) {
        sel.active = true;
    }
    if changed || scrolled {
        pty.selection.set(sel);
    }

    changed || scrolled || keep_ticking
}

/// One auto-scroll tick for a held selection drag. Returns true when the
/// viewport/selection changed or is waiting for the next time-gated scroll
/// step (caller should schedule another tick).
pub fn selection_autoscroll_tick(ctx: &Context, engine: &Engine) -> bool {
    // Only continue while the left button is actually held down.
    if engine
        .renderer
        .chrome
        .pipeline
        .bindings
        .state
        .left_is_pressed
        <= 0.5
    {
        engine.selection_autoscroll_last.set(None);
        return false;
    }
    let Some((x, y)) = engine.selection_drag_pos else {
        engine.selection_autoscroll_last.set(None);
        return false;
    };
    extend_selection_drag(ctx, engine, x, y, true)
}

/// Classifies characters for double-click word selection (0 = whitespace,
/// 1 = word/identifier/path token, 2 = punctuation).
#[inline]
fn word_char_class(ch: char) -> u8 {
    if ch.is_whitespace() || ch == '\0' {
        0
    } else if ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | '~') {
        1
    } else {
        2
    }
}

/// Returns inclusive `(start_col, end_col)` of the word/token covering `col`.
pub(crate) fn word_bounds_at(row: &[Cell], col: usize) -> (usize, usize) {
    if row.is_empty() {
        return (0, 0);
    }
    let mut col = col.min(row.len() - 1);
    if row[col].ch == WIDE_CONT && col > 0 {
        col -= 1;
    }
    let cls = word_char_class(row[col].ch);
    let mut start = col;
    while start > 0 {
        let ch = row[start - 1].ch;
        if ch != WIDE_CONT && word_char_class(ch) != cls {
            break;
        }
        start -= 1;
    }
    let mut end = col;
    while end + 1 < row.len() {
        let ch = row[end + 1].ch;
        if ch != WIDE_CONT && word_char_class(ch) != cls {
            break;
        }
        end += 1;
    }
    (start, end)
}

/// Computes the next selection state and multi-click tracker entry for a left
/// mouse press at `(logical_row, logical_col)`.
///
/// Multi-click counting always runs before Shift-extend handling so that
/// `Shift + double-click` and `Shift + triple-click` select the hovered word/line
/// (including when bypassing active PTY mouse tracking), while single `Shift + click`
/// extends any already-active selection consistently across both normal and
/// mouse-tracking panes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_selection_click(
    prev_selection: Selection,
    prev_multi_click: Option<(u64, usize, usize, u8, Instant)>,
    pty_id: u64,
    logical_row: usize,
    logical_col: usize,
    forward_logical_col: usize,
    cols: usize,
    row_cells: Option<&[Cell]>,
    shift_held: bool,
    now: Instant,
) -> (Selection, (u64, usize, usize, u8, Instant), u8) {
    let click_count = match prev_multi_click {
        Some((prev_id, prev_row, prev_col, prev_count, prev_time))
            if prev_id == pty_id
                && prev_row == logical_row
                && prev_col.abs_diff(logical_col) <= 1
                && now.duration_since(prev_time) <= Duration::from_millis(400) =>
        {
            (prev_count % 3) + 1
        },
        _ => 1,
    };
    let next_multi_click = (pty_id, logical_row, logical_col, click_count, now);

    let selection = if click_count == 2
        && let Some(cells) = row_cells
    {
        let (ws, we) = word_bounds_at(cells, logical_col);
        Selection {
            active: true,
            anchor_row: logical_row,
            anchor_col: ws,
            extent_row: logical_row,
            extent_col: we,
            mode: SelectionMode::Word {
                start_col: ws,
                end_col: we,
            },
        }
    } else if click_count == 3 {
        let end_col = cols.saturating_sub(1);
        Selection {
            active: true,
            anchor_row: logical_row,
            anchor_col: 0,
            extent_row: logical_row,
            extent_col: end_col,
            mode: SelectionMode::Line,
        }
    } else if shift_held && prev_selection.active {
        // Shift+Click with an already-active selection extends it from its
        // anchor to the clicked cell (consistent across normal and
        // Shift-bypassed mouse-tracking panes).
        // Extending forward snaps to the nearest cell boundary (`forward_logical_col`)
        // so placing the I-beam between two characters selects up to the left one;
        // extending backwards keeps the exact `logical_col` unchanged.
        let anchor_col = match prev_selection.mode {
            SelectionMode::Word { start_col, end_col } => {
                if logical_row < prev_selection.anchor_row
                    || (logical_row == prev_selection.anchor_row && logical_col < start_col)
                {
                    end_col
                } else {
                    start_col
                }
            },
            SelectionMode::Line => {
                if logical_row < prev_selection.anchor_row {
                    cols.saturating_sub(1)
                } else {
                    0
                }
            },
            SelectionMode::Char => prev_selection.anchor_col,
        };
        let extent_col = if logical_row > prev_selection.anchor_row {
            forward_logical_col
        } else if logical_row == prev_selection.anchor_row && logical_col >= anchor_col {
            forward_logical_col.max(anchor_col)
        } else {
            logical_col
        };
        Selection {
            active: true,
            anchor_row: prev_selection.anchor_row,
            anchor_col,
            extent_row: logical_row,
            extent_col,
            mode: SelectionMode::Char,
        }
    } else {
        // Fresh anchor (inactive until dragged to a different cell). Never reuse
        // a stale inactive anchor or fall back to the terminal cursor.
        Selection {
            active: false,
            anchor_row: logical_row,
            anchor_col: logical_col,
            extent_row: logical_row,
            extent_col: logical_col,
            mode: SelectionMode::Char,
        }
    };

    (selection, next_multi_click, click_count)
}

fn decode_pointer_shape(code: u8) -> Option<CursorIcon> {
    Some(match code {
        1 => CursorIcon::Text,
        2 => CursorIcon::Pointer,
        3 => CursorIcon::Wait,
        4 => CursorIcon::Progress,
        5 => CursorIcon::Crosshair,
        6 => CursorIcon::Move,
        7 => CursorIcon::Grab,
        8 => CursorIcon::Grabbing,
        9 => CursorIcon::NotAllowed,
        10 => CursorIcon::NoDrop,
        11 => CursorIcon::Help,
        12 => CursorIcon::AllScroll,
        13 => CursorIcon::ColResize,
        14 => CursorIcon::RowResize,
        15 => CursorIcon::EwResize,
        16 => CursorIcon::NsResize,
        17 => CursorIcon::NeswResize,
        18 => CursorIcon::NwseResize,
        19 => CursorIcon::NResize,
        20 => CursorIcon::SResize,
        21 => CursorIcon::EResize,
        22 => CursorIcon::WResize,
        23 => CursorIcon::NeResize,
        24 => CursorIcon::NwResize,
        25 => CursorIcon::SeResize,
        26 => CursorIcon::SwResize,
        27 => CursorIcon::ZoomIn,
        28 => CursorIcon::ZoomOut,
        29 => CursorIcon::Cell,
        30 => CursorIcon::Copy,
        31 => CursorIcon::Alias,
        32 => CursorIcon::ContextMenu,
        33 => CursorIcon::VerticalText,
        _ => return None,
    })
}

fn extract_pty_selection(pty: &PtyHandle) -> Option<String> {
    let sel = pty.selection.get();
    if !sel.active {
        return None;
    }
    let (sr, sc, er, ec) = sel.normalized();
    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
    let extras = pty
        .extra_table
        .read()
        .map(|g| g.clone())
        .unwrap_or_default();
    let text = sb.selected_text_with_extras(sr, sc, er, ec, &extras);
    (!text.is_empty()).then_some(text)
}

/// Visual-to-logical column mapping for selection/hit-testing.
/// Uses UAX#9-based BiDi mapping (`term::bidi`) for improved RTL/Persian/Arabic
/// behavior. Full terminal BiDi semantics require the same map to drive
/// shaping, cursor rendering, and mouse reporting end-to-end.
fn visual_to_logical_col(sb: &ScrollbackBuffer, logical_row: usize, visual_col: usize) -> usize {
    let cols = sb.cols();
    let visual_col = visual_col.min(cols.saturating_sub(1));
    let mut row = vec![Cell::BLANK; cols];
    if sb.read_row(logical_row, &mut row).is_none() {
        return visual_col;
    }
    bidi::visual_to_logical(&row, visual_col)
}

fn floating_pane_viewport_under_cursor<'a>(
    ctx: &Context,
    engine: &'a Engine,
    logical_mouse_x: f32,
    logical_mouse_y: f32,
) -> Option<(&'a PtyHandle, PaneViewportMetrics)> {
    let fp = &engine
        .renderer
        .floating_pane
        .pipeline
        .bindings
        .floating_pane;
    if !fp.is_visible
        || !matches!(
            fp.hit_test(logical_mouse_x, logical_mouse_y, ctx.screen.scale_factor),
            HitObject::FloatingPaneBody
        )
    {
        return None;
    }
    let pty = engine.floating_pane_pty()?;
    Some((
        pty,
        PaneViewportMetrics {
            content_x: fp.x,
            content_y: fp.y + FLOATING_PANE_TOP_BAR_HEIGHT,
            padding: ctx.config.pane.padding,
            scale: ctx.screen.scale_factor,
            glyph_w: ctx.glyph_size.0.max(1.0),
            glyph_h: ctx.glyph_size.1.max(1.0),
        },
    ))
}

fn pty_viewport_under_cursor<'a>(
    ctx: &Context,
    engine: &'a Engine,
    logical_mouse_x: f32,
    logical_mouse_y: f32,
) -> Option<(&'a PtyHandle, PaneViewportMetrics)> {
    if let Some(hit) =
        floating_pane_viewport_under_cursor(ctx, engine, logical_mouse_x, logical_mouse_y)
    {
        return Some(hit);
    }
    let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
    let pane_state = tab_bar.panes.get(&tab_bar.state.selected)?;
    let leaf_id = pane_state.find(logical_mouse_x, logical_mouse_y)?;
    let stack = pane_state.stacks.get(&leaf_id)?;
    let active_pane = &stack.panes[stack.active];
    let pty = active_pane.pty.as_ref()?;
    let content = pane_state
        .stack_content_rect(leaf_id)
        .unwrap_or(stack.bounds);
    if logical_mouse_x < content.x
        || logical_mouse_x >= content.x + content.w
        || logical_mouse_y < content.y
        || logical_mouse_y >= content.y + content.h
    {
        return None;
    }
    Some((
        pty,
        PaneViewportMetrics {
            content_x: content.x,
            content_y: content.y,
            padding: pane_state.padding(),
            scale: ctx.screen.scale_factor,
            glyph_w: ctx.glyph_size.0.max(1.0),
            glyph_h: ctx.glyph_size.1.max(1.0),
        },
    ))
}

fn pty_by_id(engine: &Engine, pty_id: u64) -> Option<&PtyHandle> {
    if let Some(fp) = engine.floating_pane_pty()
        && fp.pty_id.0 == pty_id
    {
        return Some(fp);
    }
    let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
    tab_bar
        .panes
        .values()
        .flat_map(|pane_state| pane_state.stacks.values())
        .flat_map(|stack| stack.panes.iter())
        .filter_map(|pane| pane.pty.as_ref())
        .find(|pty| pty.pty_id.0 == pty_id)
}

pub(super) fn pty_under_cursor<'a>(
    ctx: &Context,
    engine: &'a Engine,
    logical_mouse_x: f32,
    logical_mouse_y: f32,
) -> Option<(&'a PtyHandle, f32, f32)> {
    let (pty, metrics) = pty_viewport_under_cursor(ctx, engine, logical_mouse_x, logical_mouse_y)?;
    let (inner_x_px, inner_y_px) = metrics.inner_origin_px();
    let pane_x = logical_mouse_x - inner_x_px / metrics.scale;
    let pane_y = logical_mouse_y - inner_y_px / metrics.scale;
    Some((pty, pane_x, pane_y))
}

#[derive(Clone, Copy, Debug)]
struct HeldMouse {
    pty_id: u64,
    button: u8,
    col: u16,
    row: u16,
    cell_px: (u16, u16),
}

/// Tracks which PTY captured a mouse-button press and deduplicates motion reports
/// so Shift-bypassed selections, UI chrome clicks, and mode transitions can never
/// leak orphaned or partial SGR mouse sequences (`\x1b[<...`) into a child PTY.
#[derive(Debug)]
pub(crate) struct MouseForwardState {
    held: Option<HeldMouse>,
    last_motion_key: u64,
}

impl MouseForwardState {
    pub(crate) const fn new() -> Self {
        Self {
            held: None,
            last_motion_key: u64::MAX,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.held = None;
        self.last_motion_key = u64::MAX;
    }

    /// Returns the captured pane and last in-pane cell so a release outside the
    /// pane can still finish the mouse gesture instead of stranding the child
    /// application in a pressed state.
    pub(crate) fn held_release_target(&self, button: u8) -> Option<(u64, u16, u16, (u16, u16))> {
        let held = self.held?;
        (held.button == button).then_some((held.pty_id, held.col, held.row, held.cell_px))
    }

    /// Encodes a mouse button press or release for `pty_id`, updating captured-button
    /// state and enforcing Shift bypass and tracking-mode guards.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn handle_button(
        &mut self,
        encoder: &KeyboardEncoder,
        pty_id: u64,
        col: u16,
        row: u16,
        button: u8,
        press: bool,
        mods: u8,
        shift_bypass: bool,
        cell_px: (u16, u16),
    ) -> Option<String> {
        self.last_motion_key = u64::MAX;
        if press {
            if shift_bypass || encoder.mouse_tracking_mode == 0 {
                self.held = None;
                return None;
            }
            let seq = encoder.encode_mouse(col, row, button, true, mods, cell_px)?;
            self.held = if encoder.mouse_tracking_mode >= 2 {
                Some(HeldMouse {
                    pty_id,
                    button,
                    col,
                    row,
                    cell_px,
                })
            } else {
                None
            };
            // Treat the press cell as the last reported drag motion cell so
            // sub-cell pointer jitter before release cannot synthesize a drag
            // event for a button click.
            let motion_button = 32u8 | (button & 3);
            self.last_motion_key = ((pty_id & 0xffff) << 40)
                | ((motion_button as u64) << 32)
                | ((col as u64) << 16)
                | (row as u64);
            Some(seq)
        } else {
            let captured = self.held.take();
            if !captured.is_some_and(|h| h.pty_id == pty_id && h.button == button)
                || encoder.mouse_tracking_mode < 2
            {
                return None;
            }
            encoder.encode_mouse(col, row, button, false, mods, cell_px)
        }
    }

    /// Encodes a pointer motion event (drag in modes 1002/1003 or hover in mode 1003),
    /// deduplicating within the same cell and suppressing events during Shift bypass
    /// or active local selection.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn handle_motion(
        &mut self,
        encoder: &KeyboardEncoder,
        pty_id: u64,
        col: u16,
        row: u16,
        mods: u8,
        shift_bypass: bool,
        is_selecting: bool,
        cell_px: (u16, u16),
    ) -> Option<String> {
        if shift_bypass || is_selecting || encoder.mouse_tracking_mode < 3 {
            return None;
        }
        let held = self.held;
        if let Some(h) = self.held.as_mut()
            && h.pty_id == pty_id
        {
            h.col = col;
            h.row = row;
            h.cell_px = cell_px;
        }
        let (motion_btn, min_mode) = match held {
            Some(h) if h.pty_id == pty_id => (32u8 | (h.button & 3), 3u8),
            Some(_) => return None,
            None => (35u8, 4u8),
        };
        if encoder.mouse_tracking_mode < min_mode {
            return None;
        }
        let key = ((pty_id & 0xffff) << 40)
            | ((motion_btn as u64) << 32)
            | ((col as u64) << 16)
            | (row as u64);
        if self.last_motion_key == key {
            return None;
        }
        let seq = encoder.encode_mouse(col, row, motion_btn, true, mods, cell_px)?;
        self.last_motion_key = key;
        Some(seq)
    }
}

static MOUSE_FORWARD_STATE: Mutex<MouseForwardState> = Mutex::new(MouseForwardState::new());

/// Clears any in-flight PTY mouse-button capture (e.g. on window focus loss or
/// when an event targets UI chrome).
pub fn reset_mouse_forward_state() {
    MOUSE_FORWARD_STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .reset();
}

fn pty_mouse_cell_coords(
    pty: &PtyHandle,
    metrics: PaneViewportMetrics,
    logical_mouse_x: f32,
    logical_mouse_y: f32,
) -> (u16, u16, (u16, u16)) {
    let (cols, rows) = {
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        (sb.cols(), sb.alt_rows.load(Ordering::Acquire))
    };
    let (inner_x_px, inner_y_px) = metrics.inner_origin_px();
    let (glyph_w_px, glyph_h_px) = metrics.glyph_px();
    let max_col = cols.saturating_sub(1) as u16;
    let max_row = rows.saturating_sub(1) as u16;
    let rel_x_px = (logical_mouse_x * metrics.scale - inner_x_px).max(0.0);
    let rel_y_px = (logical_mouse_y * metrics.scale - inner_y_px).max(0.0);
    let cell_col = ((rel_x_px / glyph_w_px) as u16).min(max_col);
    let cell_row = ((rel_y_px / glyph_h_px) as u16).min(max_row);
    (cell_col, cell_row, (glyph_w_px as u16, glyph_h_px as u16))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn send_mouse_wheel_event(
    ctx: &Context,
    engine: &Engine,
    logical_mouse_x: f32,
    logical_mouse_y: f32,
    button: u8,
    mods: u8,
) {
    if ctx.key_modifiers.shift_key() {
        return;
    }
    let Some((pty, metrics)) =
        pty_viewport_under_cursor(ctx, engine, logical_mouse_x, logical_mouse_y)
    else {
        return;
    };
    let encoder = pty.keyboard_encoder();
    if encoder.mouse_tracking_mode == 0 {
        return;
    }
    let (cell_col, cell_row, cell_px) =
        pty_mouse_cell_coords(pty, metrics, logical_mouse_x, logical_mouse_y);
    if let Some(seq) = encoder.encode_mouse(cell_col, cell_row, button, true, mods, cell_px) {
        pty.write_atomic(seq.as_bytes());
    }
}

pub(super) fn mouse_mods(ctx: &Context) -> u8 {
    let mods = ctx.key_modifiers;
    let mut m = 0u8;
    if mods.shift_key() {
        m |= 4;
    }
    if mods.alt_key() {
        m |= 8;
    }
    if mods.control_key() {
        m |= 16;
    }
    m
}

/// Returns whether the platform's URL-opening modifier is held:
/// `<Cmd>` on macOS and `<Ctrl>` elsewhere.
fn url_open_modifier_held_for(mods: ModifiersState, macos: bool) -> bool {
    if macos {
        mods.meta_key()
    } else {
        mods.control_key()
    }
}

fn url_open_modifier_held(mods: ModifiersState) -> bool {
    url_open_modifier_held_for(mods, cfg!(target_os = "macos"))
}

/// Detects an `http://` or `https://` URL under `(logical_mouse_x, logical_mouse_y)`
/// when the platform URL-opening modifier is held over a non-alt-screen pane
/// (history buffer only): `<Cmd>` on macOS, `<Ctrl>` else.
///
/// Zero-cost when the modifier is not held or a menu is open. Returns `true` if
/// `engine.renderer.term.hovered_url` changed and a redraw is needed.
pub fn update_hovered_url(
    ctx: &Context,
    engine: &mut Engine,
    logical_mouse_x: f32,
    logical_mouse_y: f32,
) -> bool {
    use std::sync::atomic::Ordering;

    let next = if !url_open_modifier_held(ctx.key_modifiers)
        || engine.renderer.menu.pipeline.bindings.menu.is_visible
    {
        None
    } else {
        pty_viewport_under_cursor(ctx, engine, logical_mouse_x, logical_mouse_y).and_then(
            |(pty, metrics)| {
                if pty.keyboard_encoder().mouse_tracking_mode > 0 {
                    return None;
                }
                let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                if sb.is_alt.load(Ordering::Acquire) {
                    return None;
                }
                let alt_rows = sb.alt_rows.load(Ordering::Acquire);
                if alt_rows == 0 {
                    return None;
                }
                let total = sb.len();
                let reader = sb.reader.load(Ordering::Acquire).max(0) as usize;
                let cols = sb.cols();
                let (visual_col, logical_row) = metrics.hit_test_logical_cell(
                    logical_mouse_x,
                    logical_mouse_y,
                    cols,
                    alt_rows,
                    total,
                    reader,
                    pty.scroll_accum.get(),
                    false,
                );
                let mut row_buf = vec![Cell::BLANK; cols];
                sb.read_row(logical_row, &mut row_buf)?;
                let logical_col =
                    bidi::visual_to_logical(&row_buf, visual_col.min(cols.saturating_sub(1)));
                let extra_table = pty.extra_table.read().unwrap_or_else(|e| e.into_inner());
                let hyperlinks = sb.hyperlinks.read().unwrap_or_else(|e| e.into_inner());
                let detected = url::detect_hyperlink_or_url_at_col(
                    &row_buf,
                    &extra_table,
                    &hyperlinks,
                    logical_col,
                )?;
                Some(HoveredUrl {
                    pty_id: pty.pty_id.0,
                    logical_row,
                    start_col: detected.start_col,
                    end_col_excl: detected.end_col_excl,
                    url: detected.url,
                })
            },
        )
    };

    if engine.renderer.term.hovered_url != next {
        engine.renderer.term.hovered_url = next;
        true
    } else {
        false
    }
}

/// Resolves the pointer cursor icon while hovering inside a terminal pane
/// (when no UI drag, menu, border, stack header, or hovered URL takes priority).
///
/// Holding `<Shift>` displays the I-beam (`CursorIcon::Text`) whenever an active
/// selection can be extended or PTY mouse tracking is being bypassed for local
/// selection; releasing `<Shift>` restores the OSC 22 / default cursor.
pub(crate) fn pane_pointer_icon(
    shift_held: bool,
    selection_active: bool,
    mouse_tracking_mode: u8,
    osc22_pointer_shape: u8,
) -> CursorIcon {
    if shift_held && (selection_active || mouse_tracking_mode > 0) {
        return CursorIcon::Text;
    }
    decode_pointer_shape(osc22_pointer_shape).unwrap_or(CursorIcon::Default)
}

/// Returns `true` when any pane is actively in a text selection interaction
/// where the I-beam (`CursorIcon::Text`) cursor should be shown.
fn is_text_selecting_cursor(ctx: &Context, engine: &Engine) -> bool {
    selection_geometry(ctx, engine)
        .is_some_and(|(pty, _)| pty.selection.get().active || engine.selection_drag_pos.is_some())
}

/// Re-applies the active pointer cursor shape (OSC 22 or Shift-selection I-beam)
/// for the pane under the last known mouse position (or the focused pane if the
/// pointer has not moved yet). Called during redraws and modifier changes so
/// cursor-shape transitions take effect immediately without waiting for motion.
pub fn sync_pane_pointer_cursor(ctx: &Context, engine: &mut Engine) {
    if engine.floating_pane_is_dragging()
        || engine.floating_pane_is_resizing()
        || engine.tab_is_dragging()
        || engine.pane_is_border_dragging()
        || engine.tab_is_scrollbar_dragging()
        || engine.renderer.menu.pipeline.bindings.menu.is_visible
        || engine.renderer.term.hovered_url.is_some()
    {
        return;
    }

    if is_text_selecting_cursor(ctx, engine) {
        engine.set_cursor_icon(ctx, CursorIcon::Text);
        return;
    }

    let fp_visible = engine
        .renderer
        .floating_pane
        .pipeline
        .bindings
        .floating_pane
        .is_visible;

    let (code, selection_active, mouse_tracking_mode) =
        if let Some((lx, ly)) = engine.last_mouse_logical {
            if fp_visible {
                let fp = &engine
                    .renderer
                    .floating_pane
                    .pipeline
                    .bindings
                    .floating_pane;
                if !matches!(
                    fp.hit_test(lx, ly, ctx.screen.scale_factor),
                    HitObject::FloatingPaneBody
                ) {
                    return;
                }
            } else {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                if let Some(pane_state) = tab_bar.panes.get(&tab_bar.state.selected) {
                    if !pane_state
                        .find_borders(lx, ly, PANE_BORDER_HIT_AREA)
                        .is_empty()
                    {
                        return;
                    }
                    if let Some(leaf_id) = pane_state.find(lx, ly)
                        && let Some(content) = pane_state.stack_content_rect(leaf_id)
                        && ly < content.y
                    {
                        return;
                    }
                }
            }
            let Some((pty, _, _)) = pty_under_cursor(ctx, engine, lx, ly) else {
                return;
            };
            (
                pty.scrollback
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .pointer_shape
                    .load(Ordering::Acquire),
                pty.selection.get().active,
                pty.keyboard_encoder().mouse_tracking_mode,
            )
        } else if fp_visible {
            let Some(ref pty) = engine.floating_pane_pty else {
                return;
            };
            (
                pty.scrollback
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .pointer_shape
                    .load(Ordering::Acquire),
                pty.selection.get().active,
                pty.keyboard_encoder().mouse_tracking_mode,
            )
        } else {
            let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
            let Some(pty) = tab_bar
                .panes
                .get(&tab_bar.state.selected)
                .and_then(|ps| ps.stacks.get(&ps.focused))
                .and_then(|s| s.panes.get(s.active))
                .and_then(|p| p.pty.as_ref())
            else {
                return;
            };
            (
                pty.scrollback
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .pointer_shape
                    .load(Ordering::Acquire),
                pty.selection.get().active,
                pty.keyboard_encoder().mouse_tracking_mode,
            )
        };

    let icon = pane_pointer_icon(
        ctx.key_modifiers.shift_key(),
        selection_active,
        mouse_tracking_mode,
        code,
    );
    engine.set_cursor_icon(ctx, icon);
}

/// Responds to mouse movement.
pub struct PointerMovedHandler;

/// Responds to mouse button clicks and presses.
pub struct PointerButtonHandler;

impl PointerMovedHandler {
    /// Updates mouse position and handles hover and drag interactions.
    pub fn handle(ctx: &mut Context, engine: &mut Engine, position: PhysicalPosition<f64>) {
        let x = position.x as f32;
        let y = position.y as f32;
        let scale_factor = ctx.screen.scale_factor;

        let logical_mouse_x = x / scale_factor;
        let logical_mouse_y = y / scale_factor;
        engine.last_mouse_logical = Some((logical_mouse_x, logical_mouse_y));

        let ui_drag_active = engine.floating_pane_is_dragging()
            || engine.floating_pane_is_resizing()
            || engine.tab_is_dragging()
            || engine.pane_is_border_dragging()
            || engine.tab_is_scrollbar_dragging()
            || engine.renderer.menu.pipeline.bindings.menu.is_visible;
        if !ui_drag_active
            && let Some((pty, metrics)) =
                pty_viewport_under_cursor(ctx, engine, logical_mouse_x, logical_mouse_y)
        {
            let encoder = pty.keyboard_encoder();
            let mods = mouse_mods(ctx);
            let shift_bypass = ctx.key_modifiers.shift_key();
            let (cell_col, cell_row, cell_px) =
                pty_mouse_cell_coords(pty, metrics, logical_mouse_x, logical_mouse_y);
            let seq = MOUSE_FORWARD_STATE
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .handle_motion(
                    &encoder,
                    pty.pty_id.0,
                    cell_col,
                    cell_row,
                    mods,
                    shift_bypass,
                    pty.is_selecting.get(),
                    cell_px,
                );
            if let Some(seq) = seq {
                pty.write_atomic(seq.as_bytes());
            }
        }

        if engine.floating_pane_is_dragging() {
            engine.floating_pane_drag_to(ctx, x / scale_factor, y / scale_factor);
            ctx.window.request_redraw();
            engine.update_mouse_position(ctx, x, y);
            return;
        }

        if engine.floating_pane_is_resizing() {
            engine.floating_pane_resize_to(ctx, x / scale_factor, y / scale_factor);
            engine.set_cursor_icon(ctx, CursorIcon::NwseResize);
            ctx.window.request_redraw();
            engine.update_mouse_position(ctx, x, y);
            return;
        }

        if engine.tab_is_dragging() {
            if engine.tab_drag_to(ctx, x / scale_factor, y / scale_factor) {
                ctx.window.request_redraw();
            }
            engine.update_mouse_position(ctx, x, y);
            return;
        }

        if engine.pane_is_border_dragging() {
            if engine.pane_border_drag_to(ctx, x / scale_factor, y / scale_factor) {
                ctx.window.request_redraw();
            }
            engine.update_mouse_position(ctx, x, y);
            let border_count = engine.pane_border_drag_count();

            let cursor = if engine.renderer.menu.pipeline.bindings.menu.is_visible {
                CursorIcon::Default
            } else if border_count >= 2 {
                CursorIcon::Move
            } else if let Some(direction) = engine.pane_border_drag_direction() {
                use navix_bsp_tree::Direction;
                match direction {
                    Direction::Up | Direction::Down => CursorIcon::NsResize,
                    Direction::Left | Direction::Right => CursorIcon::EwResize,
                }
            } else {
                CursorIcon::Default
            };
            engine.set_cursor_icon(ctx, cursor);

            return;
        }

        // Extend selection while the mouse is held. Selection becomes "active"
        // (visible / copied on release) only once the mouse has moved to a
        // different cell than the anchor — a bare click without drag should
        // NOT highlight anything. Dragging past the top/bottom edge scrolls
        // the viewport (selecting beyond the visible area).
        let actively_selecting = selection_geometry(ctx, engine).is_some();
        if actively_selecting {
            engine.selection_drag_pos = Some((x / scale_factor, y / scale_factor));
        }
        if extend_selection_drag(ctx, engine, x / scale_factor, y / scale_factor, false) {
            ctx.window.request_redraw();
        }
        if actively_selecting {
            engine.set_cursor_icon(ctx, CursorIcon::Text);
            engine.update_mouse_position(ctx, x, y);
            return;
        }

        let fp_visible = engine
            .renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .is_visible;
        if fp_visible {
            let fp = &engine
                .renderer
                .floating_pane
                .pipeline
                .bindings
                .floating_pane;
            if !engine.renderer.menu.pipeline.bindings.menu.is_visible
                && matches!(
                    fp.hit_test(x / scale_factor, y / scale_factor, ctx.screen.scale_factor),
                    HitObject::FloatingPaneResize
                )
            {
                engine.set_cursor_icon(ctx, CursorIcon::NwseResize);
            } else {
                engine.set_cursor_icon(ctx, CursorIcon::Default);
            }
        } else {
            let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
            if let Some(pane_state) = tab_bar.panes.get(&tab_bar.state.selected) {
                let borders = pane_state.find_borders(
                    x / scale_factor,
                    y / scale_factor,
                    PANE_BORDER_HIT_AREA,
                );
                if !borders.is_empty() && !engine.is_linux_layout_locked() {
                    let cursor = if engine.renderer.menu.pipeline.bindings.menu.is_visible {
                        CursorIcon::Default
                    } else if borders.len() >= 2 {
                        CursorIcon::Move
                    } else if let Some((_, split)) = borders.first() {
                        use navix_bsp_tree::Split;
                        match split {
                            Split::Vertical => CursorIcon::EwResize,
                            Split::Horizontal => CursorIcon::NsResize,
                        }
                    } else {
                        CursorIcon::Default
                    };
                    engine.set_cursor_icon(ctx, cursor);
                } else {
                    engine.set_cursor_icon(ctx, CursorIcon::Default);
                }
            } else {
                engine.set_cursor_icon(ctx, CursorIcon::Default);
            }
        }

        let mut dirty = engine.floating_pane_update_hover(x / scale_factor, y / scale_factor);
        if !fp_visible && !engine.renderer.menu.pipeline.bindings.menu.is_visible {
            let (stack_dirty, over_header) =
                engine.pane_stack_update_hover(ctx, logical_mouse_x, logical_mouse_y);
            dirty |= stack_dirty;
            if over_header {
                engine.set_cursor_icon(ctx, CursorIcon::Pointer);
            }
        }
        dirty |= update_hovered_url(ctx, engine, logical_mouse_x, logical_mouse_y);
        if engine.renderer.term.hovered_url.is_some() {
            engine.set_cursor_icon(ctx, CursorIcon::Pointer);
        } else if !engine.renderer.menu.pipeline.bindings.menu.is_visible
            && engine.last_cursor_icon == CursorIcon::Default
            && let Some((pty, _, _)) =
                pty_under_cursor(ctx, engine, logical_mouse_x, logical_mouse_y)
        {
            let code = pty
                .scrollback
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .pointer_shape
                .load(Ordering::Acquire);
            let icon = pane_pointer_icon(
                ctx.key_modifiers.shift_key(),
                pty.selection.get().active,
                pty.keyboard_encoder().mouse_tracking_mode,
                code,
            );
            engine.set_cursor_icon(ctx, icon);
        }

        if engine.tab_is_scrollbar_dragging() {
            dirty |= engine.tab_scrollbar_drag_to(ctx, x / scale_factor, y / scale_factor);
        } else if engine.renderer.menu.pipeline.bindings.menu.is_visible {
            let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
            dirty = menu.update_hover(x / scale_factor, y / scale_factor);
            let is_toggle = matches!(
                menu.hit_test(x / scale_factor, y / scale_factor),
                HitObject::SearchToggleCase
                    | HitObject::ToastAction
                    | HitObject::MenuCheckbox
                    | HitObject::MenuDialogButton(_)
            );
            if dirty {
                if menu.cache_key.is_dialog() {
                    engine.menu_render(ctx);
                } else {
                    engine.menu_update();
                }
            }
            if is_toggle {
                engine.set_cursor_icon(ctx, CursorIcon::Pointer);
            }
        }

        dirty |= engine.update_mouse_position(ctx, x, y);

        if dirty {
            ctx.window.request_redraw();
        }
    }
}

impl PointerButtonHandler {
    /// Handles mouse button events by performing picking and dispatching actions.
    pub fn handle(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        state: ElementState,
        button: ButtonSource,
        position: PhysicalPosition<f64>,
    ) {
        let is_pressed = matches!(state, ElementState::Pressed);
        let mut dirty = false;

        let scale_factor = ctx.screen.scale_factor;
        let x = position.x as f32;
        let y = position.y as f32;
        let logical_mouse_x = x / scale_factor;
        let logical_mouse_y = y / scale_factor;
        engine.last_mouse_logical = Some((logical_mouse_x, logical_mouse_y));

        let shift_held = ctx.key_modifiers.shift_key();
        let menu_blocks_pty = {
            let menu = &engine.renderer.menu.pipeline.bindings.menu;
            menu.is_visible
                && (menu.contains(logical_mouse_x, logical_mouse_y) || menu.cache_key.is_dialog())
        };
        let mut pty_consumed_button = false;
        if menu_blocks_pty {
            reset_mouse_forward_state();
        } else if let Some(btn) = mouse_button_kind(&button) {
            if let Some((pty, metrics)) =
                pty_viewport_under_cursor(ctx, engine, logical_mouse_x, logical_mouse_y)
            {
                let encoder = pty.keyboard_encoder();
                let mods = mouse_mods(ctx);
                let (cell_col, cell_row, cell_px) =
                    pty_mouse_cell_coords(pty, metrics, logical_mouse_x, logical_mouse_y);
                let seq = MOUSE_FORWARD_STATE
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .handle_button(
                        &encoder,
                        pty.pty_id.0,
                        cell_col,
                        cell_row,
                        btn,
                        is_pressed,
                        mods,
                        shift_held,
                        cell_px,
                    );
                if let Some(seq) = seq {
                    pty.write_atomic(seq.as_bytes());
                    pty_consumed_button = true;
                }
            } else if !is_pressed {
                // Finishing a press outside the pane still must deliver the
                // button release to the captured PTY, otherwise TUIs remain
                // stuck in a pressed/drag state and later clicks misbehave.
                let held = MOUSE_FORWARD_STATE
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .held_release_target(btn);
                if let Some((pty_id, col, row, cell_px)) = held
                    && let Some(pty) = pty_by_id(engine, pty_id)
                {
                    let encoder = pty.keyboard_encoder();
                    let mods = mouse_mods(ctx);
                    let seq = MOUSE_FORWARD_STATE
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .handle_button(
                            &encoder, pty_id, col, row, btn, false, mods, shift_held, cell_px,
                        );
                    if let Some(seq) = seq {
                        pty.write_atomic(seq.as_bytes());
                        pty_consumed_button = true;
                    }
                } else {
                    reset_mouse_forward_state();
                }
            } else {
                reset_mouse_forward_state();
            }
        }

        let use_native_menu = Self::use_native_context_menu(ctx);

        if is_pressed {
            match button {
                ButtonSource::Mouse(MouseButton::Left) => {
                    dirty |= Self::on_press(ctx, engine, event_loop, conf_path, position);
                },
                ButtonSource::Mouse(MouseButton::Right)
                    if use_native_menu && !pty_consumed_button =>
                {
                    dirty |= Self::on_right_click(ctx, engine, event_loop, conf_path, position);
                },
                _ => (),
            }
        } else {
            // The release event for the PTY is already handled above via
            // MOUSE_FORWARD_STATE (only when the matching press was forwarded).
            // Here we only need to dispatch UI-side handling for each button.
            match button {
                ButtonSource::Mouse(MouseButton::Left) => {
                    dirty |= Self::on_click(ctx, engine, event_loop, conf_path, position);
                },
                ButtonSource::Mouse(MouseButton::Right)
                    if !use_native_menu && !pty_consumed_button =>
                {
                    let tracking = pty_under_cursor(ctx, engine, logical_mouse_x, logical_mouse_y)
                        .is_some_and(|(pty, _, _)| pty.keyboard_encoder().mouse_tracking_mode > 0);
                    if !tracking || shift_held {
                        dirty |= Self::on_right_click(ctx, engine, event_loop, conf_path, position);
                    }
                },
                ButtonSource::Mouse(MouseButton::Middle)
                    if ctx.config.terminal.middle_click_paste && !pty_consumed_button =>
                {
                    let logical_x = position.x as f32 / ctx.screen.scale_factor;
                    let logical_y = position.y as f32 / ctx.screen.scale_factor;
                    let tracking = pty_under_cursor(ctx, engine, logical_x, logical_y)
                        .is_some_and(|(pty, _, _)| pty.keyboard_encoder().mouse_tracking_mode > 0);
                    if !tracking || shift_held {
                        dirty |= ActionHandler::handle(
                            ctx,
                            engine,
                            event_loop,
                            conf_path,
                            Action::Paste,
                        );
                    }
                },
                _ => (),
            };
        }

        if matches!(button, ButtonSource::Mouse(MouseButton::Left)) {
            engine.update_mouse_pressed(ctx, is_pressed);
        }

        if dirty {
            ctx.window.request_redraw();
        }
    }

    fn clear_selections_except(engine: &Engine, exclude: Option<PtyId>) -> bool {
        let mut cleared_any = false;
        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        if let Some(pane_state) = tab_bar.panes.get(&tab_bar.state.selected) {
            for stack in pane_state.stacks.values() {
                for pane in &stack.panes {
                    if let Some(other_pty) = &pane.pty
                        && exclude != Some(other_pty.pty_id)
                    {
                        let mut sel = other_pty.selection.get();
                        if sel.active {
                            sel.active = false;
                            other_pty.selection.set(sel);
                            other_pty.is_selecting.set(false);
                            cleared_any = true;
                        }
                    }
                }
            }
        }
        if let Some(fp_pty) = engine.floating_pane_pty()
            && exclude != Some(fp_pty.pty_id)
        {
            let mut sel = fp_pty.selection.get();
            if sel.active {
                sel.active = false;
                fp_pty.selection.set(sel);
                fp_pty.is_selecting.set(false);
                cleared_any = true;
            }
        }
        cleared_any
    }

    fn start_selection(
        ctx: &Context,
        engine: &mut Engine,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    ) {
        use std::sync::atomic::Ordering;

        let Some((pty, metrics)) =
            pty_viewport_under_cursor(ctx, engine, logical_mouse_x, logical_mouse_y)
        else {
            return;
        };
        if pty.helix.borrow().is_some() {
            let (visual_col, logical_row) = {
                let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                let alt_rows = sb.alt_rows.load(Ordering::Acquire);
                let total = sb.len();
                let is_alt = sb.is_alt.load(Ordering::Acquire);
                let reader = if is_alt {
                    0
                } else {
                    sb.reader.load(Ordering::Acquire).max(0) as usize
                };
                let cols = sb.cols();
                let (visual_col, _, logical_row) = metrics.hit_test_logical_cell_bounds(
                    logical_mouse_x,
                    logical_mouse_y,
                    cols,
                    alt_rows,
                    total,
                    reader,
                    pty.scroll_accum.get(),
                    is_alt,
                );
                (visual_col, logical_row)
            };
            if HelixController::move_cursor_by_click(pty, logical_row, visual_col) {
                ctx.window.request_redraw();
            }
            return;
        }
        // Don't start selection if mouse tracking is on (unless Shift is held to override),
        // but still clear any existing active selection on an unmodified click.
        let shift_held = ctx.key_modifiers.shift_key();
        let encoder = pty.keyboard_encoder();
        if encoder.mouse_tracking_mode > 0 && !shift_held {
            engine.pane_multi_click.set(None);
            if Self::clear_selections_except(engine, None) {
                ctx.window.request_redraw();
            }
            return;
        }

        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let alt_rows = sb.alt_rows.load(Ordering::Acquire);
        let total = sb.len();
        let is_alt = sb.is_alt.load(Ordering::Acquire);
        let reader = if is_alt {
            0
        } else {
            sb.reader.load(Ordering::Acquire).max(0) as usize
        };
        let sb_cols = sb.cols();
        let (visual_col, forward_visual_col, logical_row) = metrics.hit_test_logical_cell_bounds(
            logical_mouse_x,
            logical_mouse_y,
            sb_cols,
            alt_rows,
            total,
            reader,
            pty.scroll_accum.get(),
            is_alt,
        );
        let logical_col = visual_to_logical_col(&sb, logical_row, visual_col);
        let forward_logical_col = visual_to_logical_col(&sb, logical_row, forward_visual_col);

        let clicked_id = pty.pty_id;
        let mut click_row_buf = vec![Cell::BLANK; sb_cols];
        let has_click_row = sb.read_row(logical_row, &mut click_row_buf).is_some();

        // Cmd+Click on macOS or Ctrl+Click elsewhere on an `http://` or
        // `https://` URL in the history buffer opens it in the OS browser
        // instead of extending selection.
        let clicked_url = if url_open_modifier_held(ctx.key_modifiers)
            && !is_alt
            && encoder.mouse_tracking_mode == 0
            && has_click_row
        {
            let extra_table = pty.extra_table.read().unwrap_or_else(|e| e.into_inner());
            let hyperlinks = sb.hyperlinks.read().unwrap_or_else(|e| e.into_inner());
            url::detect_hyperlink_or_url_at_col(
                &click_row_buf,
                &extra_table,
                &hyperlinks,
                logical_col,
            )
            .map(|d| d.url)
        } else {
            None
        };
        drop(sb);

        let now = Instant::now();
        let prev_sel = pty.selection.get();
        let (next_sel, next_multi_click, click_count) = resolve_selection_click(
            prev_sel,
            engine.pane_multi_click.get(),
            clicked_id.0,
            logical_row,
            logical_col,
            forward_logical_col,
            sb_cols,
            has_click_row.then_some(click_row_buf.as_slice()),
            shift_held,
            now,
        );

        if click_count == 1
            && let Some(url) = clicked_url
        {
            url::open_url(&url);
            return;
        }

        engine.pane_multi_click.set(Some(next_multi_click));
        let mut cleared_any = prev_sel.active || next_sel.active;
        pty.selection.set(next_sel);
        pty.is_selecting.set(true);
        if next_sel.active {
            engine.set_cursor_icon(ctx, CursorIcon::Text);
        }

        // Also clear any active selection in other panes (or floating pane) so
        // clicking anywhere immediately deselects previous highlights.
        cleared_any |= Self::clear_selections_except(engine, Some(clicked_id));

        if cleared_any {
            ctx.window.request_redraw();
        }
    }

    fn on_press(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        position: PhysicalPosition<f64>,
    ) -> bool {
        if engine.renderer.menu.pipeline.bindings.menu.is_visible {
            return false;
        }

        engine.tab_reset_pending_close();

        // A click anywhere drops an in-progress rename's select-all: editing
        // continues with a caret, like clicking inside a text field. Runs
        // before the hit test so a double-click that starts a rename still
        // selects everything.
        engine.tab_rename_clear_selection(ctx);

        let logical_mouse_x = position.x as f32 / ctx.screen.scale_factor;
        let logical_mouse_y = position.y as f32 / ctx.screen.scale_factor;

        {
            let fp = &engine
                .renderer
                .floating_pane
                .pipeline
                .bindings
                .floating_pane;
            match fp.hit_test(logical_mouse_x, logical_mouse_y, ctx.screen.scale_factor) {
                HitObject::FloatingPaneClose => {
                    engine.floating_pane_close_pressed();
                    return true;
                },
                HitObject::FloatingPaneTopBar => {
                    engine.floating_pane_drag_begin(logical_mouse_x, logical_mouse_y);
                    return true;
                },
                HitObject::FloatingPaneResize => {
                    if HelixController::has_any_helix(engine) {
                        HelixController::exit_all_helix(ctx, engine);
                    }
                    engine.floating_pane_resize_begin(logical_mouse_x, logical_mouse_y);
                    return true;
                },
                HitObject::FloatingPaneBody => {
                    Self::start_selection(ctx, engine, logical_mouse_x, logical_mouse_y);
                    return true;
                },
                _ => (),
            }
        }

        let bindings = &mut engine.renderer.chrome.pipeline.bindings;
        match bindings.hit_test(logical_mouse_x, logical_mouse_y) {
            HitObject::Toolbar | HitObject::TabBarEmpty => {
                bindings.toolbar_double_clicked = bindings
                    .toolbar_double_click
                    .check(logical_mouse_x, logical_mouse_y);
                if !bindings.toolbar_double_clicked && ctx.profile.allows_window_drag() {
                    let _ = ctx.window.drag_window().map_err(|err| {
                        error!(error = %err, "failed to drag window");
                    });
                }
                false
            },
            HitObject::TabsScrollbarThumb => {
                engine.tab_scrollbar_drag_begin();
                true
            },
            HitObject::TabsScrollbarTrack => {
                engine.tab_scrollbar_jump(ctx, logical_mouse_x, logical_mouse_y);
                true
            },
            HitObject::Tab(id, _) => {
                let is_double = if engine.tab_double_click.0 == Some(id) {
                    engine
                        .tab_double_click
                        .1
                        .check(logical_mouse_x, logical_mouse_y)
                } else {
                    engine.tab_double_click.0 = Some(id);
                    engine.tab_double_click.1.reset();
                    engine
                        .tab_double_click
                        .1
                        .check(logical_mouse_x, logical_mouse_y);
                    false
                };
                if is_double {
                    engine.tab_double_click.1.reset();
                    engine.tab_rename_begin(ctx, id)
                } else {
                    if engine.tab_rename.as_ref().is_some_and(|r| r.tab_id != id) {
                        engine.tab_rename_cancel(ctx);
                    }
                    engine.tab_drag_begin(ctx, id, logical_mouse_x, logical_mouse_y)
                }
            },
            HitObject::Pane(id) => {
                engine.tab_rename_cancel(ctx);
                let header_hit = {
                    let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                    tab_bar
                        .panes
                        .get(&tab_bar.state.selected)
                        .and_then(|ps| ps.stack_header_hit(id, logical_mouse_x, logical_mouse_y))
                };
                if let Some((idx, over_close)) = header_hit {
                    if over_close {
                        return CloseHandler::request_stack_pane_close(
                            ctx, engine, event_loop, conf_path, id, idx,
                        );
                    }
                    if engine.pane_stack_select_at(ctx, id, logical_mouse_y) {
                        return true;
                    }
                }
                let dirty = engine.pane_focus(ctx, id);
                Self::start_selection(ctx, engine, logical_mouse_x, logical_mouse_y);
                dirty
            },
            HitObject::PaneBorder(split_id, direction) => {
                if HelixController::has_any_helix(engine) {
                    HelixController::exit_all_helix(ctx, engine);
                }
                engine.pane_border_drag_begin(
                    split_id,
                    direction,
                    logical_mouse_x,
                    logical_mouse_y,
                );
                true
            },
            HitObject::CloseButton | HitObject::MaximizeButton | HitObject::MinimizeButton => true,
            _ => false,
        }
    }

    fn on_click(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        position: PhysicalPosition<f64>,
    ) -> bool {
        // NOTE: the button-release PTY event is already sent unconditionally at
        // the top of `handle()` (via send_mouse_event with is_pressed=false).
        // Do NOT send it again here — duplicate release events confuse htop and
        // other apps' click detection.

        if engine.floating_pane_is_dragging() {
            engine.floating_pane_drag_end();
            return true;
        }

        if engine.floating_pane_is_resizing() {
            engine.floating_pane_resize_end(ctx);
            return true;
        }

        if engine.floating_pane_close_is_pressed() {
            engine.floating_pane_close(ctx);
            return true;
        }

        if engine.tab_is_dragging() {
            return engine.tab_drag_end(ctx);
        }

        if engine.pane_is_border_dragging() {
            engine.pane_border_drag_end();
            return true;
        }

        if engine.tab_is_scrollbar_dragging() {
            engine.tab_scrollbar_drag_end();
            return true;
        }

        // Clear mouse selection drag state on release (regular panes + floating pane),
        // optionally copying active selections when `terminal.copy_on_select` is enabled.
        let copy_on_select = ctx.config.terminal.copy_on_select;
        let mut copy_text: Option<String> = None;
        let mut was_selecting = false;
        engine.selection_drag_pos = None;
        engine.selection_autoscroll_last.set(None);
        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        if let Some(pane_state) = tab_bar.panes.get(&tab_bar.state.selected) {
            for stack in pane_state.stacks.values() {
                for pane in &stack.panes {
                    if let Some(pty) = &pane.pty {
                        if pty.is_selecting.get() {
                            was_selecting = true;
                            if copy_on_select && pty.selection.get().active {
                                copy_text = extract_pty_selection(pty);
                            }
                        }
                        pty.is_selecting.set(false);
                    }
                }
            }
        }
        if let Some(fp_pty) = engine.floating_pane_pty() {
            if fp_pty.is_selecting.get() {
                was_selecting = true;
                if copy_on_select && fp_pty.selection.get().active {
                    copy_text = extract_pty_selection(fp_pty);
                }
            }
            fp_pty.is_selecting.set(false);
        }
        if was_selecting {
            sync_pane_pointer_cursor(ctx, engine);
        }
        if let Some(text) = copy_text
            && !text.is_empty()
        {
            let _ = clipboard::write_text(&text);
        }

        let logical_mouse_x = position.x as f32 / ctx.screen.scale_factor;
        let logical_mouse_y = position.y as f32 / ctx.screen.scale_factor;

        let menu_hit = {
            let menu = &engine.renderer.menu.pipeline.bindings.menu;
            menu.hit_test(logical_mouse_x, logical_mouse_y)
        };
        match menu_hit {
            HitObject::MenuCheckbox => {
                return CloseHandler::toggle_never_ask_again(ctx, engine);
            },
            HitObject::MenuDialogButton(button) => {
                let is_capture = {
                    let menu = &engine.renderer.menu.pipeline.bindings.menu;
                    menu.cache_key == MenuCacheKey::CaptureDialog
                };
                if is_capture {
                    return ScreenshotHandler::dialog_button(ctx, engine, button);
                }
                return CloseHandler::dialog_button(ctx, engine, event_loop, conf_path, button);
            },
            HitObject::ToastAction => {
                let action = engine.toast.as_ref().and_then(|t| t.action.clone());
                engine.hide_toast(ctx);
                match action {
                    Some(ToastAction::OpenPath(path)) => {
                        #[cfg(target_os = "macos")]
                        let _ = Command::new("open").arg(&path).spawn();
                        #[cfg(target_os = "linux")]
                        let _ = Command::new("xdg-open").arg(&path).spawn();
                    },
                    Some(ToastAction::Restart) => {
                        restart_application(ctx, engine, event_loop, conf_path);
                    },
                    None => {},
                }
                return true;
            },
            HitObject::Toast => {
                // Clicking anywhere on a screenshot toast opens the file;
                // clicking outside the Restart button on a restart toast only dismisses.
                let action = engine.toast.as_ref().and_then(|t| t.action.clone());
                engine.hide_toast(ctx);
                if let Some(ToastAction::OpenPath(path)) = action {
                    #[cfg(target_os = "macos")]
                    let _ = Command::new("open").arg(&path).spawn();
                    #[cfg(target_os = "linux")]
                    let _ = Command::new("xdg-open").arg(&path).spawn();
                }
                return true;
            },
            HitObject::MenuAction(action) => {
                let mut dirty = engine.escape(ctx);
                dirty |= ActionHandler::handle(ctx, engine, event_loop, conf_path, action);
                return dirty;
            },
            HitObject::MenuShortcut(target) => {
                let mut dirty = engine.escape(ctx);
                dirty |= ShortcutsHandler::activate(ctx, engine, event_loop, conf_path, target);
                return dirty;
            },
            HitObject::MenuStep(kind, delta) => {
                if handle_menu_stepper(ctx, engine, conf_path, kind, delta) {
                    open_overflow_menu(ctx, engine);
                    return true;
                }
                return false;
            },
            HitObject::SearchToggleCase => {
                return if HelixController::is_active_focused(engine) {
                    HelixController::toggle_search_case(ctx, engine)
                } else {
                    SearchHandler::toggle_case(ctx, engine)
                };
            },
            HitObject::MenuSplitter => return false,
            HitObject::MenuOutside => return engine.escape(ctx),
            _ => (),
        };

        let bindings = &mut engine.renderer.chrome.pipeline.bindings;
        match bindings.hit_test(logical_mouse_x, logical_mouse_y) {
            HitObject::CloseButton => {
                ActionHandler::handle(ctx, engine, event_loop, conf_path, Action::Quit)
            },
            HitObject::MinimizeButton => {
                ActionHandler::handle(ctx, engine, event_loop, conf_path, Action::WindowMinimize)
            },
            HitObject::MaximizeButton => {
                ActionHandler::handle(ctx, engine, event_loop, conf_path, Action::WindowMaximize)
            },
            HitObject::Overflow => {
                open_overflow_menu(ctx, engine);
                true
            },
            HitObject::TabCloseButton(id) => CloseHandler::request_tab_close(
                ctx,
                engine,
                event_loop,
                conf_path,
                Some(id),
                Action::TabClose(None),
            ),
            HitObject::TabNewButton => {
                engine.tab_create_new_button(ctx);
                true
            },
            HitObject::Toolbar | HitObject::TabBarEmpty => {
                if bindings.toolbar_double_clicked {
                    bindings.toolbar_double_clicked = false;
                    return ActionHandler::handle(
                        ctx,
                        engine,
                        event_loop,
                        conf_path,
                        Action::WindowMaximize,
                    );
                }
                false
            },
            _ => false,
        }
    }

    #[inline]
    fn use_native_context_menu(ctx: &Context) -> bool {
        #[cfg(target_os = "macos")]
        {
            matches!(ctx.config.window.context_menu, ContextMenuStyle::Native)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = ctx;
            false
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn show_context_menu(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        position: PhysicalPosition<f64>,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
        cache_key: MenuCacheKey,
        items: Vec<MenuItem>,
    ) -> bool {
        #[cfg(target_os = "macos")]
        if Self::use_native_context_menu(ctx) {
            let dirty = engine.escape(ctx);
            let _ = native_menu::defer_context_menu(ctx, position, &items);
            return dirty;
        }

        let _ = (event_loop, conf_path, position);
        let bottom_tab_bar = matches!(ctx.config.tab.position, TabBarPosition::Bottom);
        let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
        menu.set_items(cache_key, items);
        let anchor_y = custom_context_menu_anchor_y(
            logical_mouse_y,
            menu.height(),
            ctx.screen.logical_height(),
            bottom_tab_bar,
        );
        menu.show(ctx, logical_mouse_x, anchor_y);
        engine.menu_render(ctx);
        true
    }

    fn on_right_click(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        position: PhysicalPosition<f64>,
    ) -> bool {
        engine.tab_reset_pending_close();

        let logical_mouse_x = position.x as f32 / ctx.screen.scale_factor;
        let logical_mouse_y = position.y as f32 / ctx.screen.scale_factor;

        let menu_hit = {
            let menu = &engine.renderer.menu.pipeline.bindings.menu;
            menu.hit_test(logical_mouse_x, logical_mouse_y)
        };
        let dialog_key = {
            let menu = &engine.renderer.menu.pipeline.bindings.menu;
            (menu.is_visible && menu.cache_key.is_dialog()).then_some(menu.cache_key)
        };
        if let Some(dialog_key) = dialog_key {
            match menu_hit {
                HitObject::MenuCheckbox if dialog_key == MenuCacheKey::CloseConfirm => {
                    return CloseHandler::toggle_never_ask_again(ctx, engine);
                },
                HitObject::MenuDialogButton(button) => {
                    if dialog_key == MenuCacheKey::CaptureDialog {
                        return ScreenshotHandler::dialog_button(ctx, engine, button);
                    }
                    return CloseHandler::dialog_button(ctx, engine, event_loop, conf_path, button);
                },
                _ => return engine.escape(ctx),
            }
        }

        {
            let fp = &engine
                .renderer
                .floating_pane
                .pipeline
                .bindings
                .floating_pane;
            let hit = fp.hit_test(logical_mouse_x, logical_mouse_y, ctx.screen.scale_factor);
            if hit == HitObject::FloatingPaneBody {
                return Self::show_context_menu(
                    ctx,
                    engine,
                    event_loop,
                    conf_path,
                    position,
                    logical_mouse_x,
                    logical_mouse_y,
                    MenuCacheKey::FloatingPane,
                    MenuItem::floating_pane_items(),
                );
            }
            if !matches!(hit, HitObject::None) {
                engine.escape(ctx);
                return true;
            }
        }

        match menu_hit {
            HitObject::MenuAction(action) => {
                let mut dirty = engine.escape(ctx);
                dirty |= ActionHandler::handle(ctx, engine, event_loop, conf_path, action);
                return dirty;
            },
            HitObject::MenuShortcut(target) => {
                let mut dirty = engine.escape(ctx);
                dirty |= ShortcutsHandler::activate(ctx, engine, event_loop, conf_path, target);
                return dirty;
            },
            HitObject::SearchToggleCase => {
                return if HelixController::is_active_focused(engine) {
                    HelixController::toggle_search_case(ctx, engine)
                } else {
                    SearchHandler::toggle_case(ctx, engine)
                };
            },
            HitObject::MenuSplitter => return false,
            HitObject::MenuOutside => (),
            _ => (),
        };

        let tab_hit = {
            let bindings = &mut engine.renderer.chrome.pipeline.bindings;
            bindings.hit_test(logical_mouse_x, logical_mouse_y)
        };

        if let HitObject::Tab(id, pinned) = &tab_hit {
            let cache_key = if *pinned {
                MenuCacheKey::PinnedTabMenu
            } else {
                MenuCacheKey::TabMenu
            };
            return Self::show_context_menu(
                ctx,
                engine,
                event_loop,
                conf_path,
                position,
                logical_mouse_x,
                logical_mouse_y,
                cache_key,
                MenuItem::tab_items(*id, *pinned),
            );
        };

        if ctx.config.window.toolbar
            && matches!(tab_hit, HitObject::TabBarEmpty | HitObject::Toolbar)
        {
            return Self::show_context_menu(
                ctx,
                engine,
                event_loop,
                conf_path,
                position,
                logical_mouse_x,
                logical_mouse_y,
                MenuCacheKey::TabBarMenu,
                MenuItem::tab_bar_context_items(ctx.config.tab.position),
            );
        }

        let decorations = ctx.config.window.decorations_state();
        if logical_mouse_y < TOOLBAR_HEIGHT
            && (decorations.toolbar
                || (decorations.custom_buttons && logical_mouse_x < TABS_LEFT_INSET_SHOW_BUTTONS))
        {
            return engine.escape(ctx);
        }

        Self::show_context_menu(
            ctx,
            engine,
            event_loop,
            conf_path,
            position,
            logical_mouse_x,
            logical_mouse_y,
            MenuCacheKey::ContextMenu,
            MenuItem::context_items(
                logical_mouse_x,
                logical_mouse_y,
                ctx.profile.tab_bar_available,
            ),
        )
    }
}

fn mouse_button_kind(button: &ButtonSource) -> Option<u8> {
    match button {
        ButtonSource::Mouse(MouseButton::Left) => Some(0),
        ButtonSource::Mouse(MouseButton::Middle) => Some(1),
        ButtonSource::Mouse(MouseButton::Right) => Some(2),
        _ => None,
    }
}

/// If `exe` is the main executable inside a macOS `.app` bundle
/// (`.../Foo.app/Contents/MacOS/foo`), returns the `.app` bundle directory.
#[cfg(any(target_os = "macos", test))]
fn macos_app_bundle(exe: &Path) -> Option<PathBuf> {
    let macos_dir = exe.parent()?;
    if macos_dir.file_name()? != "MacOS" {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name()? != "Contents" {
        return None;
    }
    let app_dir = contents_dir.parent()?;
    if app_dir.extension()? == "app" {
        Some(app_dir.to_path_buf())
    } else {
        None
    }
}

/// Computes the custom context menu's top Y. When the tab bar sits at the
/// bottom, a menu triggered from that bar opens above it (over the button)
/// instead of being clamped down over/under the tab bar.
fn custom_context_menu_anchor_y(
    mouse_y: f32,
    menu_height: f32,
    logical_height: f32,
    bottom_tab_bar: bool,
) -> f32 {
    if bottom_tab_bar && mouse_y >= logical_height - TOOLBAR_HEIGHT {
        let visible_height =
            menu_height.min((logical_height - 2.0 * MENU_PADDING).max(MENU_ITEM_HEIGHT));
        (logical_height - TOOLBAR_HEIGHT - visible_height - MENU_PADDING).max(MENU_PADDING)
    } else {
        mouse_y
    }
}

/// Rebuilds and reopens the toolbar overflow menu at its current toolbar edge.
fn open_overflow_menu(ctx: &Context, engine: &mut Engine) {
    let items = match ctx.profile.overflow_profile {
        OverflowProfile::Main => {
            MenuItem::overflow_items(ctx.config.scale_factor, ctx.config.terminal.font_size)
        },
        OverflowProfile::Quick => MenuItem::quick_overflow_items(),
    };
    #[cfg(target_os = "macos")]
    if PointerButtonHandler::use_native_context_menu(ctx)
        && native_menu::defer_overflow_menu(ctx, ctx.profile.overflow_profile, &items)
    {
        return;
    }
    let (menu_width, menu_height) = {
        let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
        menu.set_items(MenuCacheKey::OverflowMenu, items);
        (menu.width, menu.height())
    };
    let (anchor_x, anchor_y) = {
        let bindings = &engine.renderer.chrome.pipeline.bindings;
        match bindings.toolbar.position() {
            TabBarPosition::Left => {
                let overflow_right = bindings.toolbar.sidebar_width
                    - bindings.overflow.margin_right
                    + bindings.overflow.size;
                (
                    (overflow_right - menu_width).max(8.0),
                    bindings.toolbar.height - bindings.overflow.dot_gap,
                )
            },
            TabBarPosition::Bottom => (
                ctx.screen.logical_width(),
                (ctx.screen.logical_height() - bindings.toolbar.height - menu_height
                    + bindings.overflow.dot_gap)
                    .max(8.0),
            ),
            TabBarPosition::Top | TabBarPosition::Right => (
                ctx.screen.logical_width(),
                bindings.toolbar.height - bindings.overflow.dot_gap,
            ),
        }
    };
    let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
    menu.show(ctx, anchor_x, anchor_y);
    engine.menu_render(ctx);
}

/// Applies a menu stepper click, persists the relevant setting, and reloads config.
pub(crate) fn handle_menu_stepper(
    ctx: &mut Context,
    engine: &mut Engine,
    conf_path: &str,
    kind: MenuStepperKind,
    delta: i8,
) -> bool {
    match kind {
        MenuStepperKind::ScaleFactor => {
            let current = ctx.config.scale_factor;
            let next = stepped_scale_factor(current, delta);
            if (next - current).abs() <= f64::EPSILON {
                return false;
            }
            let edits = BTreeMap::from([("scale_factor".to_owned(), format!("{next:.1}"))]);
            if let Err(err) = navix_settings::save_config(conf_path, &edits) {
                error!(
                    error = %err,
                    path = conf_path,
                    "failed to save scale factor"
                );
                return false;
            }
            match ctx.reload_config(engine, conf_path) {
                Ok(_) => true,
                Err(err) => {
                    error!(
                        error = %err,
                        path = conf_path,
                        "failed to reload config after changing scale factor"
                    );
                    false
                },
            }
        },
        MenuStepperKind::FontSize => {
            let current = ctx.config.terminal.font_size;
            let next = stepped_font_size(current, delta);
            if (next - current).abs() <= f32::EPSILON {
                return false;
            }
            let edits = BTreeMap::from([("terminal.font_size".to_owned(), format!("{next:.1}"))]);
            if let Err(err) = navix_settings::save_config(conf_path, &edits) {
                error!(
                    error = %err,
                    path = conf_path,
                    "failed to save font size"
                );
                return false;
            }
            match ctx.reload_config(engine, conf_path) {
                Ok(_) => true,
                Err(err) => {
                    error!(
                        error = %err,
                        path = conf_path,
                        "failed to reload config after changing font size"
                    );
                    false
                },
            }
        },
    }
}

/// Persists the current session, spawns a fresh Navix instance with `conf_path`,
/// and cleanly exits the current process.
fn restart_application(
    ctx: &Context,
    engine: &mut Engine,
    event_loop: &dyn ActiveEventLoop,
    conf_path: &str,
) {
    session::save_session(engine);
    let spawn_result = env::current_exe().and_then(|exe| {
        #[cfg(target_os = "macos")]
        if let Some(app_bundle) = macos_app_bundle(&exe) {
            return Command::new("open")
                .arg("-n")
                .arg(&app_bundle)
                .arg("--args")
                .arg("--config")
                .arg(conf_path)
                .spawn();
        }
        Command::new(&exe).arg("--config").arg(conf_path).spawn()
    });
    match spawn_result {
        Ok(_) => close_window(ctx, event_loop),
        Err(err) => {
            error!(error = %err, "failed to restart application");
            engine.show_toast(
                ctx,
                "Failed to restart — please restart manually".to_owned(),
                None,
            );
        },
    }
}

#[cfg(test)]
mod url_modifier_tests {
    use winit::keyboard::ModifiersState;

    use super::url_open_modifier_held_for;

    #[test]
    fn url_open_modifier_is_command_on_macos_and_control_elsewhere() {
        assert!(url_open_modifier_held_for(ModifiersState::META, true));
        assert!(!url_open_modifier_held_for(ModifiersState::CONTROL, true));
        assert!(!url_open_modifier_held_for(ModifiersState::SHIFT, true));

        assert!(url_open_modifier_held_for(ModifiersState::CONTROL, false));
        assert!(!url_open_modifier_held_for(ModifiersState::META, false));
        assert!(!url_open_modifier_held_for(ModifiersState::SHIFT, false));
    }
}

#[cfg(test)]
mod restart_tests {
    use std::path::Path;

    use super::macos_app_bundle;

    #[test]
    fn test_macos_app_bundle_detects_bundle_path() {
        let exe = Path::new("/Applications/Navix.app/Contents/MacOS/navix");
        assert_eq!(
            macos_app_bundle(exe).as_deref(),
            Some(Path::new("/Applications/Navix.app"))
        );
    }

    #[test]
    fn test_macos_app_bundle_ignores_standalone_binary() {
        assert_eq!(macos_app_bundle(Path::new("/usr/local/bin/navix")), None);
        assert_eq!(
            macos_app_bundle(Path::new("/tmp/target/release/navix")),
            None
        );
    }
}

#[cfg(test)]
mod mouse_selection_and_sgr_tests {
    use std::time::{Duration, Instant};

    use super::{MouseForwardState, PaneViewportMetrics, resolve_selection_click, word_bounds_at};
    use crate::term::{
        KeyboardEncoder,
        pty::{Selection, SelectionMode},
        scrollback::{Cell, ScrollbackBuffer, WIDE_CONT},
    };

    fn make_row(cols: usize, text: &str) -> Vec<Cell> {
        let mut row = vec![Cell::BLANK; cols];
        for (i, ch) in text.chars().take(cols).enumerate() {
            row[i] = Cell { ch, ..Cell::BLANK };
        }
        row
    }

    #[test]
    fn shift_double_click_selects_hovered_word_with_nonzero_scrollback_offset() {
        let cols = 64;
        let visible_rows = 20;
        let total_rows = 60;
        let sb = ScrollbackBuffer::new(cols, visible_rows, 200);
        for i in 0..total_rows {
            let line = format!("commit hash{i:04x} author-name-row{i}");
            sb.push_row(&make_row(cols, &line), false);
        }

        // Scroll back 18 rows into history: viewport_start = 60 - 20 - 18 = 22.
        let reader = 18usize;
        let viewport_start = total_rows - visible_rows - reader;
        assert_eq!(viewport_start, 22);

        // HiDPI 2x with fractional logical glyph size (rounds to 17x33 px) and stacked pane offset.
        let metrics = PaneViewportMetrics {
            content_x: 12.0,
            content_y: 44.0,
            padding: 8.0,
            scale: 2.0,
            glyph_w: 8.4,
            glyph_h: 16.3,
        };
        let (inner_x_px, inner_y_px) = metrics.inner_origin_px();
        let (glyph_w_px, glyph_h_px) = metrics.glyph_px();

        // Target screen row 5 -> logical row 27, col 10 (inside "hash001b").
        let target_screen_row = 5usize;
        let target_col = 10usize;
        let mouse_logical_x = (inner_x_px + (target_col as f32 + 0.5) * glyph_w_px) / metrics.scale;
        let mouse_logical_y =
            (inner_y_px + (target_screen_row as f32 + 0.5) * glyph_h_px) / metrics.scale;

        let (visual_col, logical_row) = metrics.hit_test_logical_cell(
            mouse_logical_x,
            mouse_logical_y,
            cols,
            visible_rows,
            total_rows,
            reader,
            0.0,
            false,
        );
        assert_eq!(visual_col, target_col);
        assert_eq!(logical_row, viewport_start + target_screen_row);

        let mut row_buf = vec![Cell::BLANK; cols];
        sb.read_row(logical_row, &mut row_buf).unwrap();

        // Stale inactive anchor from an earlier click at row 2 col 4 must NOT be used.
        let stale_inactive = Selection {
            active: false,
            anchor_row: 2,
            anchor_col: 4,
            extent_row: 2,
            extent_col: 4,
            mode: SelectionMode::Char,
        };
        let t0 = Instant::now();
        let (sel1, mc1, c1) = resolve_selection_click(
            stale_inactive,
            None,
            1,
            logical_row,
            visual_col,
            visual_col,
            cols,
            Some(&row_buf),
            true,
            t0,
        );
        assert_eq!(c1, 1);
        assert!(
            !sel1.active,
            "Shift+click with only a stale inactive anchor must not select an unrelated block"
        );
        assert_eq!(
            (sel1.anchor_row, sel1.anchor_col),
            (logical_row, target_col)
        );

        let (sel2, _mc2, c2) = resolve_selection_click(
            sel1,
            Some(mc1),
            1,
            logical_row,
            visual_col,
            visual_col,
            cols,
            Some(&row_buf),
            true,
            t0 + Duration::from_millis(120),
        );
        assert_eq!(c2, 2);
        assert!(sel2.active);
        assert_eq!(
            sel2.mode,
            SelectionMode::Word {
                start_col: 7,
                end_col: 14
            }
        );
        let (sr, sc, er, ec) = sel2.normalized();
        assert_eq!(
            sb.selected_text_with_extras(sr, sc, er, ec, &[]),
            "hash001b"
        );
    }

    #[test]
    fn shift_double_click_over_existing_active_selection_selects_hovered_word() {
        let cols = 40;
        let row_buf = make_row(cols, "commit be64d2ec999f fix mouse");
        let existing_active = Selection {
            active: true,
            anchor_row: 1,
            anchor_col: 0,
            extent_row: 3,
            extent_col: 10,
            mode: SelectionMode::Char,
        };
        let t0 = Instant::now();
        let (sel1, mc1, c1) = resolve_selection_click(
            existing_active,
            None,
            7,
            15,
            10,
            10,
            cols,
            Some(&row_buf),
            true,
            t0,
        );
        assert_eq!(c1, 1);
        // Second click of Shift+double-click must select ONLY the hovered word,
        // not a multi-line block from row 1 to row 15.
        let (sel2, _, c2) = resolve_selection_click(
            sel1,
            Some(mc1),
            7,
            15,
            10,
            10,
            cols,
            Some(&row_buf),
            true,
            t0 + Duration::from_millis(100),
        );
        assert_eq!(c2, 2);
        assert_eq!(sel2.normalized(), (15, 7, 15, 18));
    }

    #[test]
    fn shift_bypass_in_mouse_tracking_ignores_stale_anchor_and_alt_reader() {
        let cols = 50;
        let visible_rows = 24;
        let total_rows = 80;
        let metrics = PaneViewportMetrics {
            content_x: 0.0,
            content_y: 36.0,
            padding: 6.0,
            scale: 2.0,
            glyph_w: 8.0,
            glyph_h: 16.0,
        };
        let (inner_x_px, inner_y_px) = metrics.inner_origin_px();
        let (glyph_w_px, glyph_h_px) = metrics.glyph_px();
        let mouse_x = (inner_x_px + 10.5 * glyph_w_px) / metrics.scale;
        let mouse_y = (inner_y_px + 4.5 * glyph_h_px) / metrics.scale;

        // Alt screen must ignore any stale non-zero scrollback `reader`.
        let (col, row) = metrics.hit_test_logical_cell(
            mouse_x,
            mouse_y,
            cols,
            visible_rows,
            total_rows,
            25,
            0.75,
            true,
        );
        assert_eq!(col, 10);
        assert_eq!(row, (total_rows - visible_rows) + 4);

        // With no active selection (even with a stale inactive anchor),
        // Shift+click starts a fresh anchor and Shift+double-click selects the word.
        let row_buf = make_row(cols, "commit b6d23f4f1cc87 (HEAD)");
        let stale_inactive = Selection {
            active: false,
            anchor_row: 56,
            anchor_col: 0,
            extent_row: 56,
            extent_col: 0,
            mode: SelectionMode::Char,
        };
        let t0 = Instant::now();
        let (sel1, mc1, _) = resolve_selection_click(
            stale_inactive,
            None,
            1,
            row,
            col,
            col,
            cols,
            Some(&row_buf),
            true,
            t0,
        );
        assert!(
            !sel1.active,
            "Shift-bypass click 1 with no active selection must start fresh anchor"
        );
        assert_eq!((sel1.anchor_row, sel1.anchor_col), (row, col));

        let (sel2, mc2, c2) = resolve_selection_click(
            sel1,
            Some(mc1),
            1,
            row,
            col,
            col,
            cols,
            Some(&row_buf),
            true,
            t0 + Duration::from_millis(80),
        );
        assert_eq!(c2, 2);
        assert!(sel2.active);
        assert_eq!(sel2.normalized(), (row, 7, row, 19));

        // Shift+single-click on another cell while a selection is active must
        // grow the selection to that cell (including inside `git log` / mouse-tracking apps).
        let (sel3, _, c3) = resolve_selection_click(
            sel2,
            Some(mc2),
            1,
            row + 3,
            15,
            15,
            cols,
            Some(&row_buf),
            true,
            t0 + Duration::from_millis(600),
        );
        assert_eq!(c3, 1);
        assert!(sel3.active);
        assert_eq!(sel3.normalized(), (row, 7, row + 3, 15));

        // Extending backwards from a double-clicked word keeps the entire anchor word selected.
        let (sel_back, _, _) = resolve_selection_click(
            sel2,
            Some(mc2),
            1,
            row,
            2,
            1,
            cols,
            Some(&row_buf),
            true,
            t0 + Duration::from_millis(600),
        );
        assert_eq!(sel_back.normalized(), (row, 2, row, 19));
    }

    #[test]
    fn shift_click_forward_between_chars_selects_up_to_boundary_without_changing_backward() {
        let cols = 20;
        let sb = ScrollbackBuffer::new(cols, 5, 20);
        sb.push_row(&make_row(cols, "Star"), false);
        let row_buf = make_row(cols, "Star");
        let metrics = PaneViewportMetrics {
            content_x: 0.0,
            content_y: 0.0,
            padding: 0.0,
            scale: 1.0,
            glyph_w: 10.0,
            glyph_h: 20.0,
        };
        let t0 = Instant::now();

        // "St" selected (cols 0..=1).
        let st_selected = Selection {
            active: true,
            anchor_row: 0,
            anchor_col: 0,
            extent_row: 0,
            extent_col: 1,
            mode: SelectionMode::Char,
        };

        // Placing I-beam between 'a' (col 2) and 'r' (col 3): x = 29, 30, 32 px
        // (right edge of 'a', exact boundary, or left half of 'r') -> selects "Sta" (0..=2).
        for &mouse_x in &[29.0f32, 30.0, 32.0] {
            let (col, fwd_col, row) =
                metrics.hit_test_logical_cell_bounds(mouse_x, 10.0, cols, 1, 1, 0, 0.0, false);
            let (sel, _, _) = resolve_selection_click(
                st_selected,
                None,
                1,
                row,
                col,
                fwd_col,
                cols,
                Some(&row_buf),
                true,
                t0,
            );
            let (sr, sc, er, ec) = sel.normalized();
            assert_eq!(
                sb.selected_text_with_extras(sr, sc, er, ec, &[]),
                "Sta",
                "mouse_x={mouse_x} should select 'Sta'"
            );
        }

        // Placing I-beam past the middle of 'r' (x = 36 px) -> selects "Star" (0..=3).
        let (col, fwd_col, row) =
            metrics.hit_test_logical_cell_bounds(36.0, 10.0, cols, 1, 1, 0, 0.0, false);
        let (sel_star, _, _) = resolve_selection_click(
            st_selected,
            None,
            1,
            row,
            col,
            fwd_col,
            cols,
            Some(&row_buf),
            true,
            t0,
        );
        let (sr, sc, er, ec) = sel_star.normalized();
        assert_eq!(sb.selected_text_with_extras(sr, sc, er, ec, &[]), "Star");

        // Backward extension (anchor at 'r' col 3, clicking at x = 10.5 -> col 1 't')
        // keeps exact floor-cell behavior untouched -> selects "tar" (1..=3).
        let r_selected = Selection {
            active: true,
            anchor_row: 0,
            anchor_col: 3,
            extent_row: 0,
            extent_col: 3,
            mode: SelectionMode::Char,
        };
        let (col, fwd_col, row) =
            metrics.hit_test_logical_cell_bounds(10.5, 10.0, cols, 1, 1, 0, 0.0, false);
        let (sel_back, _, _) = resolve_selection_click(
            r_selected,
            None,
            1,
            row,
            col,
            fwd_col,
            cols,
            Some(&row_buf),
            true,
            t0,
        );
        let (sr, sc, er, ec) = sel_back.normalized();
        assert_eq!(sb.selected_text_with_extras(sr, sc, er, ec, &[]), "tar");
    }

    #[test]
    fn hit_test_accounts_for_subpixel_scroll_accum_partial_top_row() {
        let metrics = PaneViewportMetrics {
            content_x: 0.0,
            content_y: 0.0,
            padding: 0.0,
            scale: 1.0,
            glyph_w: 10.0,
            glyph_h: 20.0,
        };
        // total=40, visible=10, reader=5 => viewport_start=25.
        // scroll_accum=0.6 shifts rows down by 12px, revealing row 24 in the first 12px.
        let (_, grid_top) = metrics.inner_origin_px();
        let (_, row_top) =
            metrics.hit_test_logical_cell(5.0, grid_top + 4.0, 40, 10, 40, 5, 0.6, false);
        assert_eq!(row_top, 24);
        let (_, row_first) =
            metrics.hit_test_logical_cell(5.0, grid_top + 15.0, 40, 10, 40, 5, 0.6, false);
        assert_eq!(row_first, 25);
    }

    #[test]
    fn grid_origin_stays_at_configured_padding_for_any_pane_size() {
        for (content_y, visible_rows) in [(41.0, 49), (41.0, 27), (120.0, 17)] {
            let metrics = PaneViewportMetrics {
                content_x: 0.0,
                content_y,
                padding: 8.0,
                scale: 2.0,
                glyph_w: 9.0,
                glyph_h: 18.0,
            };
            let (inner_x, inner_y) = metrics.inner_origin_px();
            assert_eq!(inner_x, 16.0);
            assert_eq!(inner_y, (content_y * 2.0 + 16.0).round());
            let (col, row) = metrics.hit_test_logical_cell(
                (inner_x + 1.0) / metrics.scale,
                (inner_y + 1.0) / metrics.scale,
                80,
                visible_rows,
                visible_rows,
                0,
                0.0,
                true,
            );
            assert_eq!((col, row), (0, 0));
        }
    }

    #[test]
    fn word_bounds_handles_wide_char_continuation_cell() {
        let mut row = vec![Cell::BLANK; 8];
        row[1].ch = '日';
        row[2].ch = WIDE_CONT;
        row[3].ch = '本';
        row[4].ch = WIDE_CONT;
        // Clicking the trailing continuation cell of '日' selects "日本" (cols 1..=4).
        assert_eq!(word_bounds_at(&row, 2), (1, 4));
    }

    #[test]
    fn sgr_mouse_forwarding_blocks_shift_bypass_and_mode_transitions() {
        let mut state = MouseForwardState::new();
        let sgr_1000 = KeyboardEncoder {
            mouse_tracking_mode: 2,
            mouse_encoding: 2,
            ..Default::default()
        };

        // 1. Shift bypass: press, drag, and release (even if Shift is released
        // before the mouse button!) must emit ZERO bytes.
        assert_eq!(
            state.handle_button(&sgr_1000, 1, 10, 5, 0, true, 4, true, (16, 32)),
            None
        );
        assert_eq!(
            state.handle_motion(&sgr_1000, 1, 12, 5, 4, true, true, (16, 32)),
            None
        );
        assert_eq!(
            state.handle_button(&sgr_1000, 1, 12, 5, 0, false, 0, false, (16, 32)),
            None
        );

        // 2. Normal click in mode 1000+1006 emits complete press & release sequences.
        assert_eq!(
            state
                .handle_button(&sgr_1000, 1, 10, 5, 0, true, 0, false, (16, 32))
                .as_deref(),
            Some("\x1b[<0;11;6M")
        );
        // Mode 1000 does not report motion.
        assert_eq!(
            state.handle_motion(&sgr_1000, 1, 11, 5, 0, false, false, (16, 32)),
            None
        );
        assert_eq!(
            state
                .handle_button(&sgr_1000, 1, 11, 5, 0, false, 0, false, (16, 32))
                .as_deref(),
            Some("\x1b[<0;12;6m")
        );

        // 3. Mode disabled mid-click (e.g. child app exited): release must NOT leak ESC[<.
        assert!(
            state
                .handle_button(&sgr_1000, 1, 5, 5, 0, true, 0, false, (16, 32))
                .is_some()
        );
        let tracking_off_encoding_left = KeyboardEncoder {
            mouse_tracking_mode: 0,
            mouse_encoding: 2, // 1006 alone without tracking mode!
            ..Default::default()
        };
        assert_eq!(
            state.handle_button(
                &tracking_off_encoding_left,
                1,
                5,
                5,
                0,
                false,
                0,
                false,
                (16, 32)
            ),
            None
        );
        assert_eq!(
            state.handle_button(
                &tracking_off_encoding_left,
                1,
                5,
                5,
                0,
                true,
                0,
                false,
                (16, 32)
            ),
            None
        );

        // 4. Mode 1002 (button-event): drag reports once per cell, hover is suppressed.
        let sgr_1002 = KeyboardEncoder {
            mouse_tracking_mode: 3,
            mouse_encoding: 2,
            ..Default::default()
        };
        assert_eq!(
            state.handle_motion(&sgr_1002, 1, 3, 4, 0, false, false, (16, 32)),
            None
        );
        assert_eq!(
            state
                .handle_button(&sgr_1002, 1, 3, 4, 0, true, 0, false, (16, 32))
                .as_deref(),
            Some("\x1b[<0;4;5M")
        );
        assert_eq!(
            state
                .handle_motion(&sgr_1002, 1, 4, 4, 0, false, false, (16, 32))
                .as_deref(),
            Some("\x1b[<32;5;5M")
        );
        // Same-cell jitter is deduplicated.
        assert_eq!(
            state.handle_motion(&sgr_1002, 1, 4, 4, 0, false, false, (16, 32)),
            None
        );
        // Release over a different pane must NOT leak to pane 2.
        assert_eq!(
            state.handle_button(&sgr_1002, 2, 4, 4, 0, false, 0, false, (16, 32)),
            None
        );

        // 5. Mode 1003 (any-event): hover emits 35, suppressed when Shift held or selecting.
        let sgr_1003 = KeyboardEncoder {
            mouse_tracking_mode: 4,
            mouse_encoding: 2,
            ..Default::default()
        };
        assert_eq!(
            state.handle_motion(&sgr_1003, 1, 6, 7, 4, true, false, (16, 32)),
            None
        );
        assert_eq!(
            state.handle_motion(&sgr_1003, 1, 6, 7, 0, false, true, (16, 32)),
            None
        );
        assert_eq!(
            state
                .handle_motion(&sgr_1003, 1, 6, 7, 0, false, false, (16, 32))
                .as_deref(),
            Some("\x1b[<35;7;8M")
        );

        // 6. Mode 9 (X10) + 1006: press-only, release never emitted.
        let x10_sgr = KeyboardEncoder {
            mouse_tracking_mode: 1,
            mouse_encoding: 2,
            ..Default::default()
        };
        assert_eq!(
            state
                .handle_button(&x10_sgr, 1, 1, 2, 0, true, 0, false, (16, 32))
                .as_deref(),
            Some("\x1b[<0;2;3M")
        );
        assert_eq!(
            state.handle_button(&x10_sgr, 1, 1, 2, 0, false, 0, false, (16, 32)),
            None
        );
    }

    #[test]
    fn press_seeds_motion_dedupe_to_press_cell() {
        let mut state = MouseForwardState::new();
        let sgr_1003 = KeyboardEncoder {
            mouse_tracking_mode: 4,
            mouse_encoding: 2,
            ..Default::default()
        };

        assert_eq!(
            state
                .handle_button(&sgr_1003, 7, 5, 5, 0, true, 0, false, (16, 32))
                .as_deref(),
            Some("\x1b[<0;6;6M")
        );
        // A pointer-move event within the press cell is still the same cell:
        // forwarding it as a drag makes TUI buttons cancel the click.
        assert_eq!(
            state.handle_motion(&sgr_1003, 7, 5, 5, 0, false, false, (16, 32)),
            None
        );
        assert_eq!(
            state
                .handle_motion(&sgr_1003, 7, 6, 5, 0, false, false, (16, 32))
                .as_deref(),
            Some("\x1b[<32;7;6M")
        );
        assert_eq!(
            state.handle_motion(&sgr_1003, 7, 6, 5, 0, false, false, (16, 32)),
            None
        );
        assert_eq!(
            state
                .handle_button(&sgr_1003, 7, 6, 5, 0, false, 0, false, (16, 32))
                .as_deref(),
            Some("\x1b[<0;7;6m")
        );
    }

    #[test]
    fn held_mouse_tracks_last_cell_for_outside_release() {
        let mut state = MouseForwardState::new();
        let sgr_1003 = KeyboardEncoder {
            mouse_tracking_mode: 4,
            mouse_encoding: 2,
            ..Default::default()
        };
        assert_eq!(state.held_release_target(0), None);
        assert!(
            state
                .handle_button(&sgr_1003, 9, 2, 3, 0, true, 0, false, (16, 32))
                .is_some()
        );
        assert_eq!(state.held_release_target(0), Some((9, 2, 3, (16, 32))));
        assert_eq!(state.held_release_target(2), None);
        assert!(
            state
                .handle_motion(&sgr_1003, 9, 4, 1, 0, false, false, (16, 32))
                .is_some()
        );
        assert_eq!(state.held_release_target(0), Some((9, 4, 1, (16, 32))));
        assert_eq!(
            state
                .handle_button(&sgr_1003, 9, 4, 1, 0, false, 0, false, (16, 32))
                .as_deref(),
            Some("\x1b[<0;5;2m")
        );
        assert_eq!(state.held_release_target(0), None);
    }

    #[test]
    fn bottom_tab_bar_custom_context_menu_opens_above_toolbar() {
        use super::custom_context_menu_anchor_y;

        // Bottom bar on a 1000px-high window: toolbar occupies 959..1000.
        let y = custom_context_menu_anchor_y(980.0, 120.0, 1000.0, true);
        assert_eq!(y, 1000.0 - 41.0 - 120.0 - 8.0);
        assert!(y + 120.0 < 1000.0 - 41.0, "menu must end above the tab bar");

        // Terminal body clicks and top tab bars keep normal cursor anchoring.
        assert_eq!(
            custom_context_menu_anchor_y(500.0, 120.0, 1000.0, true),
            500.0
        );
        assert_eq!(
            custom_context_menu_anchor_y(980.0, 120.0, 1000.0, false),
            980.0
        );
    }

    #[test]
    fn shift_hover_shows_text_cursor_when_selection_active_or_mouse_tracking() {
        use cursor_icon::CursorIcon;

        use super::pane_pointer_icon;

        // Normal mode without selection: Shift does not change default cursor.
        assert_eq!(pane_pointer_icon(true, false, 0, 0), CursorIcon::Default);
        assert_eq!(pane_pointer_icon(false, false, 0, 0), CursorIcon::Default);

        // Normal mode with active selection: holding Shift shows I-beam, releasing restores normal.
        assert_eq!(pane_pointer_icon(true, true, 0, 0), CursorIcon::Text);
        assert_eq!(pane_pointer_icon(false, true, 0, 0), CursorIcon::Default);

        // Mouse-tracking mode (e.g. git log / less --mouse): holding Shift shows I-beam
        // whether starting or extending a selection, releasing restores normal/OSC 22 cursor.
        assert_eq!(pane_pointer_icon(true, false, 2, 0), CursorIcon::Text);
        assert_eq!(pane_pointer_icon(true, true, 2, 0), CursorIcon::Text);
        assert_eq!(pane_pointer_icon(false, true, 2, 0), CursorIcon::Default);
        assert_eq!(pane_pointer_icon(false, true, 2, 2), CursorIcon::Pointer);
    }
}
