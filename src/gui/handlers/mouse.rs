use cursor_icon::CursorIcon;
use winit::{
    dpi::PhysicalPosition,
    event::{ButtonSource, ElementState, MouseButton},
    event_loop::ActiveEventLoop,
};

use crate::{
    gui::{
        Context,
        handlers::{Action, ActionHandler, HitObject, close_window},
        render::{
            Engine,
            operators::{FloatingPaneOperator, MenuOperator, PaneOperator, TabOperator},
        },
        uniforms::TOOLBAR_HEIGHT,
        widgets::{
            FLOATING_PANE_TOP_BAR_HEIGHT, MenuCacheKey, MenuItem, PANE_BORDER_HIT_AREA,
            TABS_LEFT_INSET_SHOW_BUTTONS,
        },
    },
    term::pty::PtyHandle,
};

fn cell_under_cursor<'a>(
    ctx: &Context,
    engine: &'a Engine,
    logical_mouse_x: f32,
    logical_mouse_y: f32,
) -> Option<(&'a PtyHandle, usize, usize)> {
    let (pty, pane_x, pane_y) = pty_under_cursor(ctx, engine, logical_mouse_x, logical_mouse_y)?;
    let scale = ctx.screen.scale_factor;
    let glyph_w_px = (ctx.glyph_size.0 * scale).round().max(1.0);
    let glyph_h_px = (ctx.glyph_size.1 * scale).round().max(1.0);
    let col = ((pane_x * scale).max(0.0) / glyph_w_px) as usize;
    let row = ((pane_y * scale).max(0.0) / glyph_h_px) as usize;
    Some((pty, col, row))
}

/// Returns the pane/PTY that currently owns a selection drag plus its inner
/// geometry in logical pixels: `(pty, x, y, w, h, cell_w, cell_h)`.
fn selection_geometry<'a>(
    ctx: &Context,
    engine: &'a Engine,
) -> Option<(&'a PtyHandle, f32, f32, f32, f32, f32, f32)> {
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
            let padding = ctx.config.pane.padding;
            let x = fp.x + padding;
            let y = fp.y + FLOATING_PANE_TOP_BAR_HEIGHT + padding;
            let w = (fp.width - 2.0 * padding).max(1.0);
            let h = (fp.height - FLOATING_PANE_TOP_BAR_HEIGHT - 2.0 * padding).max(1.0);
            return Some((
                fp_pty,
                x,
                y,
                w,
                h,
                ctx.glyph_size.0.max(1.0),
                ctx.glyph_size.1.max(1.0),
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
    let padding = pane_state.padding();
    let content = pane_state
        .stack_content_rect(pane_state.focused)
        .unwrap_or(stack.bounds);
    Some((
        pty,
        content.x + padding,
        content.y + padding,
        (content.w - 2.0 * padding).max(1.0),
        (content.h - 2.0 * padding).max(1.0),
        pane_state.glyph_w().max(1.0),
        pane_state.glyph_h().max(1.0),
    ))
}

/// Computes `(lines_per_step, step_interval)` for selection drag auto-scroll
/// based on how far (in logical pixels) the pointer is beyond the pane edge,
/// scaled by the configured `scroll_speed` multiplier.
#[inline]
fn autoscroll_pace(distance: f32, cell_h: f32, scroll_speed: f32) -> (i64, std::time::Duration) {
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
        (1, std::time::Duration::from_millis(ms))
    } else {
        let lines = (lines_per_sec * 0.025).round().max(1.0) as i64;
        (lines, std::time::Duration::from_millis(25))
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
    let Some((pty, inner_x, inner_y, _inner_w, inner_h, cell_w, cell_h)) =
        selection_geometry(ctx, engine)
    else {
        return false;
    };

    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
    let visible = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire);
    if visible == 0 {
        return false;
    }
    let cols = sb.cols();
    let total = sb.len();
    let is_alt = sb.is_alt.load(std::sync::atomic::Ordering::Acquire);
    let reader = sb.reader.load(std::sync::atomic::Ordering::Acquire).max(0);
    let max_reader = total.saturating_sub(visible) as i64;

    // Determine whether the pointer is in the top or bottom auto-scroll edge zone.
    let edge_scroll: Option<(i64, f32)> = if !is_alt {
        if mouse_y < inner_y + cell_h * 0.5 && reader < max_reader {
            Some((1, (inner_y - mouse_y).max(0.0)))
        } else if mouse_y > inner_y + inner_h - cell_h * 0.5 && reader > 0 {
            Some((-1, (mouse_y - (inner_y + inner_h)).max(0.0)))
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
            let now = std::time::Instant::now();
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
        sb.reader
            .store(new_reader, std::sync::atomic::Ordering::Release);
    }

    let viewport_start = total
        .saturating_sub(visible)
        .saturating_sub(new_reader.max(0) as usize);
    let screen_row =
        (((mouse_y - inner_y) / cell_h).floor().max(0.0) as usize).min(visible.saturating_sub(1));
    let visual_col =
        (((mouse_x - inner_x) / cell_w).floor().max(0.0) as usize).min(cols.saturating_sub(1));
    let logical_row = viewport_start + screen_row;
    let logical_col = visual_to_logical_col(&sb, logical_row, visual_col);

    let mut sel = pty.selection.get();
    let (target_col, target_row) = match sel.mode {
        crate::term::pty::SelectionMode::Line => {
            if logical_row < sel.anchor_row {
                sel.anchor_col = cols.saturating_sub(1);
                (0, logical_row)
            } else {
                sel.anchor_col = 0;
                (cols.saturating_sub(1), logical_row)
            }
        },
        crate::term::pty::SelectionMode::Word => {
            let mut row_buf = vec![crate::term::scrollback::Cell::BLANK; cols];
            if sb.read_row(logical_row, &mut row_buf).is_some() {
                let (ws, we) = word_bounds_at(&row_buf, logical_col);
                if logical_row < sel.anchor_row
                    || (logical_row == sel.anchor_row && logical_col < sel.anchor_col)
                {
                    (ws, logical_row)
                } else {
                    (we, logical_row)
                }
            } else {
                (logical_col, logical_row)
            }
        },
        crate::term::pty::SelectionMode::Char => (logical_col, logical_row),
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
fn word_bounds_at(row: &[crate::term::scrollback::Cell], col: usize) -> (usize, usize) {
    if row.is_empty() {
        return (0, 0);
    }
    let col = col.min(row.len() - 1);
    let cls = word_char_class(row[col].ch);
    let mut start = col;
    while start > 0 {
        let ch = row[start - 1].ch;
        if ch != crate::term::scrollback::WIDE_CONT && word_char_class(ch) != cls {
            break;
        }
        start -= 1;
    }
    let mut end = col;
    while end + 1 < row.len() {
        let ch = row[end + 1].ch;
        if ch != crate::term::scrollback::WIDE_CONT && word_char_class(ch) != cls {
            break;
        }
        end += 1;
    }
    (start, end)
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
fn visual_to_logical_col(
    sb: &crate::term::scrollback::ScrollbackBuffer,
    logical_row: usize,
    visual_col: usize,
) -> usize {
    let cols = sb.cols();
    let visual_col = visual_col.min(cols.saturating_sub(1));
    let mut row = vec![crate::term::scrollback::Cell::BLANK; cols];
    if sb.read_row(logical_row, &mut row).is_none() {
        return visual_col;
    }
    crate::term::bidi::visual_to_logical(&row, visual_col)
}

fn floating_pane_pty_under_cursor<'a>(
    ctx: &Context,
    engine: &'a Engine,
    logical_mouse_x: f32,
    logical_mouse_y: f32,
) -> Option<(&'a PtyHandle, f32, f32)> {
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
    let scale = ctx.screen.scale_factor;
    let padding = ctx.config.pane.padding;
    let inner_x = (fp.x * scale + padding * scale).round() / scale;
    let inner_y = ((fp.y + FLOATING_PANE_TOP_BAR_HEIGHT) * scale + padding * scale).round() / scale;
    let pane_x = logical_mouse_x - inner_x;
    let pane_y = logical_mouse_y - inner_y;
    Some((pty, pane_x, pane_y))
}

pub(super) fn pty_under_cursor<'a>(
    ctx: &Context,
    engine: &'a Engine,
    logical_mouse_x: f32,
    logical_mouse_y: f32,
) -> Option<(&'a PtyHandle, f32, f32)> {
    if let Some(hit) = floating_pane_pty_under_cursor(ctx, engine, logical_mouse_x, logical_mouse_y)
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
    let scale = ctx.screen.scale_factor;
    let padding = pane_state.padding();
    let inner_x = (content.x * scale + padding * scale).round() / scale;
    let inner_y = (content.y * scale + padding * scale).round() / scale;
    let pane_x = logical_mouse_x - inner_x;
    let pane_y = logical_mouse_y - inner_y;
    Some((pty, pane_x, pane_y))
}

/// Currently held mouse button (0 = left, 1 = middle, 2 = right, `u8::MAX` = none)
/// for XTerm/SGR button-event (1002) and any-event (1003) motion reporting.
static HELD_MOUSE_BUTTON: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(u8::MAX);
/// Last motion event `(button << 32) | (col << 16) | row` sent to a PTY so
/// sub-cell pointer jitter does not spam duplicate motion sequences.
static LAST_MOTION_KEY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);

#[allow(clippy::too_many_arguments)]
pub(super) fn send_mouse_event(
    ctx: &Context,
    engine: &Engine,
    logical_mouse_x: f32,
    logical_mouse_y: f32,
    button: u8,
    press: bool,
    mods: u8,
    min_tracking_mode: u8,
) {
    let Some((pty, pane_x, pane_y)) =
        pty_under_cursor(ctx, engine, logical_mouse_x, logical_mouse_y)
    else {
        return;
    };

    let encoder = pty.keyboard_encoder();
    if encoder.mouse_tracking_mode < min_tracking_mode {
        // Allow through if encoding is set (e.g. mode 1006 alone enables SGR-format events)
        if min_tracking_mode > 1 || encoder.mouse_encoding == 0 {
            return;
        }
    }

    let scale = ctx.screen.scale_factor;
    let glyph_w_px = (ctx.glyph_size.0 * scale).round().max(1.0);
    let glyph_h_px = (ctx.glyph_size.1 * scale).round().max(1.0);
    let (max_col, max_row) = {
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let cols = sb.cols().saturating_sub(1);
        let rows = sb
            .alt_rows
            .load(std::sync::atomic::Ordering::Acquire)
            .saturating_sub(1);
        (cols as u16, rows as u16)
    };
    let cell_col = (((pane_x * scale).max(0.0) / glyph_w_px) as u16).min(max_col);
    let cell_row = (((pane_y * scale).max(0.0) / glyph_h_px) as u16).min(max_row);

    // Deduplicate motion events (bit 32 set) within the same cell.
    if button & 32 != 0 {
        let key = ((button as u64) << 32) | ((cell_col as u64) << 16) | (cell_row as u64);
        if LAST_MOTION_KEY.swap(key, std::sync::atomic::Ordering::Relaxed) == key {
            return;
        }
    }

    if let Some(seq) = encoder.encode_mouse(
        cell_col,
        cell_row,
        button,
        press,
        mods,
        (glyph_w_px as u16, glyph_h_px as u16),
    ) {
        pty.write(seq.as_bytes());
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

/// Detects an `http://` or `https://` URL under `(logical_mouse_x, logical_mouse_y)`
/// when `<Shift>` is held over a non-alt-screen pane (history buffer only).
///
/// Zero-cost when `<Shift>` is not held or a menu is open. Returns `true` if
/// `engine.renderer.term.hovered_url` changed and a redraw is needed.
pub fn update_hovered_url(
    ctx: &Context,
    engine: &mut Engine,
    logical_mouse_x: f32,
    logical_mouse_y: f32,
) -> bool {
    use std::sync::atomic::Ordering;

    let next = if !ctx.key_modifiers.shift_key()
        || engine.renderer.menu.pipeline.bindings.menu.is_visible
    {
        None
    } else {
        cell_under_cursor(ctx, engine, logical_mouse_x, logical_mouse_y).and_then(
            |(pty, visual_col, screen_row)| {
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
                let viewport_start = total.saturating_sub(alt_rows).saturating_sub(reader);
                let logical_row = viewport_start + screen_row.min(alt_rows.saturating_sub(1));
                let cols = sb.cols();
                let mut row_buf = vec![crate::term::scrollback::Cell::BLANK; cols];
                sb.read_row(logical_row, &mut row_buf)?;
                let logical_col = crate::term::bidi::visual_to_logical(
                    &row_buf,
                    visual_col.min(cols.saturating_sub(1)),
                );
                let extra_table = pty.extra_table.read().unwrap_or_else(|e| e.into_inner());
                let hyperlinks = sb.hyperlinks.read().unwrap_or_else(|e| e.into_inner());
                let detected = crate::term::url::detect_hyperlink_or_url_at_col(
                    &row_buf,
                    &extra_table,
                    &hyperlinks,
                    logical_col,
                )?;
                Some(crate::gui::render::components::term::HoveredUrl {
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

/// Re-applies the active OSC 22 pointer cursor shape for the pane under the
/// last known mouse position (or the focused pane if the pointer has not moved
/// yet). Called during redraws so cursor-shape changes take effect immediately
/// without waiting for a pointer-move event.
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

    let fp_visible = engine
        .renderer
        .floating_pane
        .pipeline
        .bindings
        .floating_pane
        .is_visible;

    let code = if let Some((lx, ly)) = engine.last_mouse_logical {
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
        pty.scrollback
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .pointer_shape
            .load(std::sync::atomic::Ordering::Acquire)
    } else if fp_visible {
        let Some(ref pty) = engine.floating_pane_pty else {
            return;
        };
        pty.scrollback
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .pointer_shape
            .load(std::sync::atomic::Ordering::Acquire)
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
        pty.scrollback
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .pointer_shape
            .load(std::sync::atomic::Ordering::Acquire)
    };

    let icon = decode_pointer_shape(code).unwrap_or(CursorIcon::Default);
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

        let mods = mouse_mods(ctx);
        let held = HELD_MOUSE_BUTTON.load(std::sync::atomic::Ordering::Relaxed);
        // XTerm/SGR mouse motion encoding:
        // - Drag with button held (modes 1002 & 1003): button = 32 | held_btn
        // - Hover with no button held (mode 1003 only): button = 35 (32 | 3)
        let (motion_btn, min_mode) = if held != u8::MAX {
            (32u8 | (held & 3), 3u8)
        } else {
            (35u8, 4u8)
        };
        send_mouse_event(
            ctx,
            engine,
            logical_mouse_x,
            logical_mouse_y,
            motion_btn,
            true,
            mods,
            min_mode,
        );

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
        if selection_geometry(ctx, engine).is_some() {
            engine.selection_drag_pos = Some((x / scale_factor, y / scale_factor));
        }
        if extend_selection_drag(ctx, engine, x / scale_factor, y / scale_factor, false) {
            ctx.window.request_redraw();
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
                if !borders.is_empty() {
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
                .load(std::sync::atomic::Ordering::Acquire);
            if let Some(icon) = decode_pointer_shape(code) {
                engine.set_cursor_icon(ctx, icon);
            }
        }

        if engine.tab_is_scrollbar_dragging() {
            dirty |= engine.tab_scrollbar_drag_to(ctx, x / scale_factor, y / scale_factor);
        } else if engine.renderer.menu.pipeline.bindings.menu.is_visible {
            let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
            dirty = menu.update_hover(x / scale_factor, y / scale_factor);
            let is_toggle = matches!(
                menu.hit_test(x / scale_factor, y / scale_factor),
                HitObject::SearchToggleCase | HitObject::ToastAction
            );
            if dirty {
                engine.menu_update();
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

        let menu_blocks_pty = {
            let menu = &engine.renderer.menu.pipeline.bindings.menu;
            menu.is_visible && menu.contains(logical_mouse_x, logical_mouse_y)
        };
        if !menu_blocks_pty {
            let mods = mouse_mods(ctx);
            let (btn, scroll) = mouse_button_kind(&button);
            if scroll {
                let scr_btn = if btn == 5 { 5u8 } else { 4u8 };
                send_mouse_event(
                    ctx,
                    engine,
                    logical_mouse_x,
                    logical_mouse_y,
                    scr_btn,
                    true,
                    mods,
                    1,
                );
            } else {
                if is_pressed {
                    HELD_MOUSE_BUTTON.store(btn, std::sync::atomic::Ordering::Relaxed);
                } else {
                    HELD_MOUSE_BUTTON.store(u8::MAX, std::sync::atomic::Ordering::Relaxed);
                }
                LAST_MOTION_KEY.store(u64::MAX, std::sync::atomic::Ordering::Relaxed);
                send_mouse_event(
                    ctx,
                    engine,
                    logical_mouse_x,
                    logical_mouse_y,
                    btn,
                    is_pressed,
                    mods,
                    1,
                );
            }
        }

        let use_native_menu = Self::use_native_context_menu(ctx);

        if is_pressed {
            match button {
                ButtonSource::Mouse(MouseButton::Left) => {
                    dirty |= Self::on_press(ctx, engine, position);
                },
                ButtonSource::Mouse(MouseButton::Right) if use_native_menu => {
                    dirty |= Self::on_right_click(ctx, engine, event_loop, conf_path, position);
                },
                _ => (),
            }
        } else {
            // The release event for the PTY is already sent unconditionally at
            // the top of handle() via send_mouse_event (with is_pressed=false).
            // Here we only need to dispatch UI-side handling for each button.
            match button {
                ButtonSource::Mouse(MouseButton::Left) => {
                    dirty |= Self::on_click(ctx, engine, event_loop, conf_path, position);
                },
                ButtonSource::Mouse(MouseButton::Right) if !use_native_menu => {
                    dirty |= Self::on_right_click(ctx, engine, event_loop, conf_path, position);
                },
                ButtonSource::Mouse(MouseButton::Middle)
                    if ctx.config.terminal.middle_click_paste =>
                {
                    let logical_x = position.x as f32 / ctx.screen.scale_factor;
                    let logical_y = position.y as f32 / ctx.screen.scale_factor;
                    let tracking = pty_under_cursor(ctx, engine, logical_x, logical_y)
                        .is_some_and(|(pty, _, _)| pty.keyboard_encoder().mouse_tracking_mode > 0);
                    if !tracking {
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

    fn start_selection(
        ctx: &Context,
        engine: &mut Engine,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    ) {
        use std::sync::atomic::Ordering;

        let Some((pty, visual_col, screen_row)) =
            cell_under_cursor(ctx, engine, logical_mouse_x, logical_mouse_y)
        else {
            return;
        };
        // Don't start selection if mouse tracking is on (unless Shift is held to override).
        let shift_held = ctx.key_modifiers.shift_key();
        let encoder = pty.keyboard_encoder();
        if encoder.mouse_tracking_mode > 0 && !shift_held {
            return;
        }

        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let alt_rows = sb.alt_rows.load(Ordering::Acquire);
        let total = sb.len();
        let reader = sb.reader.load(Ordering::Acquire).max(0) as usize;
        let is_alt = sb.is_alt.load(Ordering::Acquire);
        let viewport_start = total.saturating_sub(alt_rows).saturating_sub(reader);
        let logical_row = viewport_start + screen_row.min(alt_rows.saturating_sub(1));
        let logical_col = visual_to_logical_col(&sb, logical_row, visual_col);

        // Shift+Click on an `http://` or `https://` URL in the history buffer
        // opens it in the OS browser instead of extending selection.
        let clicked_url = if shift_held && !is_alt && encoder.mouse_tracking_mode == 0 {
            let cols = sb.cols();
            let mut row_buf = vec![crate::term::scrollback::Cell::BLANK; cols];
            let extra_table = pty.extra_table.read().unwrap_or_else(|e| e.into_inner());
            let hyperlinks = sb.hyperlinks.read().unwrap_or_else(|e| e.into_inner());
            sb.read_row(logical_row, &mut row_buf)
                .and_then(|_| {
                    crate::term::url::detect_hyperlink_or_url_at_col(
                        &row_buf,
                        &extra_table,
                        &hyperlinks,
                        logical_col,
                    )
                })
                .map(|d| d.url)
        } else {
            None
        };
        let clicked_id = pty.pty_id;
        let sb_cols = sb.cols();
        let mut click_row_buf = vec![crate::term::scrollback::Cell::BLANK; sb_cols];
        let has_click_row = sb.read_row(logical_row, &mut click_row_buf).is_some();
        drop(sb);

        if let Some(url) = clicked_url {
            crate::term::url::open_url(&url);
            return;
        }

        // Shift+Click: extend selection from the existing anchor (or terminal cursor
        // if no prior anchor exists) up to the clicked cell.
        if shift_held {
            let prev = pty.selection.get();
            let (anchor_row, anchor_col) =
                if prev.active || prev.anchor_row != 0 || prev.anchor_col != 0 {
                    (prev.anchor_row, prev.anchor_col)
                } else {
                    let cursor = pty.cursor_state();
                    let cur_row = if is_alt {
                        viewport_start + cursor.row
                    } else {
                        cursor.row
                    };
                    (cur_row, cursor.col)
                };
            pty.selection.set(crate::term::pty::Selection {
                active: true,
                anchor_row,
                anchor_col,
                extent_row: logical_row,
                extent_col: logical_col,
                mode: crate::term::pty::SelectionMode::Char,
            });
            pty.is_selecting.set(true);
            ctx.window.request_redraw();
            return;
        }

        // Track multi-click count (1 = char, 2 = word, 3 = line) within 400ms.
        let now = std::time::Instant::now();
        let click_count = match engine.pane_multi_click.get() {
            Some((prev_id, prev_row, prev_col, prev_count, prev_time))
                if prev_id == clicked_id.0
                    && prev_row == logical_row
                    && prev_col.abs_diff(logical_col) <= 1
                    && now.duration_since(prev_time) <= std::time::Duration::from_millis(400) =>
            {
                (prev_count % 3) + 1
            },
            _ => 1,
        };
        engine.pane_multi_click.set(Some((
            clicked_id.0,
            logical_row,
            logical_col,
            click_count,
            now,
        )));

        let mut cleared_any = pty.selection.get().active;
        if click_count == 2 && has_click_row {
            let (ws, we) = word_bounds_at(&click_row_buf, logical_col);
            pty.selection.set(crate::term::pty::Selection {
                active: true,
                anchor_row: logical_row,
                anchor_col: ws,
                extent_row: logical_row,
                extent_col: we,
                mode: crate::term::pty::SelectionMode::Word,
            });
            pty.is_selecting.set(true);
            cleared_any = true;
        } else if click_count == 3 {
            let end_col = sb_cols.saturating_sub(1);
            pty.selection.set(crate::term::pty::Selection {
                active: true,
                anchor_row: logical_row,
                anchor_col: 0,
                extent_row: logical_row,
                extent_col: end_col,
                mode: crate::term::pty::SelectionMode::Line,
            });
            pty.is_selecting.set(true);
            cleared_any = true;
        } else {
            // Record the anchor point but mark selection inactive. A bare click
            // should NOT highlight a single cell — that only happens when the
            // mouse moves to a different cell (drag). The move handler activates
            // the selection once `extent != anchor`.
            pty.selection.set(crate::term::pty::Selection {
                active: false,
                anchor_row: logical_row,
                anchor_col: logical_col,
                extent_row: logical_row,
                extent_col: logical_col,
                mode: crate::term::pty::SelectionMode::Char,
            });
            pty.is_selecting.set(true);
        }

        // Also clear any active selection in other panes (or floating pane) so
        // clicking anywhere immediately deselects previous highlights.
        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        if let Some(pane_state) = tab_bar.panes.get(&tab_bar.state.selected) {
            for stack in pane_state.stacks.values() {
                for pane in &stack.panes {
                    if let Some(other_pty) = &pane.pty
                        && other_pty.pty_id != clicked_id
                    {
                        let mut sel = other_pty.selection.get();
                        if sel.active {
                            sel.active = false;
                            other_pty.selection.set(sel);
                            cleared_any = true;
                        }
                    }
                }
            }
        }
        if let Some(fp_pty) = engine.floating_pane_pty()
            && fp_pty.pty_id != clicked_id
        {
            let mut sel = fp_pty.selection.get();
            if sel.active {
                sel.active = false;
                fp_pty.selection.set(sel);
                cleared_any = true;
            }
        }

        if cleared_any {
            ctx.window.request_redraw();
        }
    }

    fn on_press(ctx: &Context, engine: &mut Engine, position: PhysicalPosition<f64>) -> bool {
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
            HitObject::Toolbar => {
                bindings.toolbar_double_clicked = bindings
                    .toolbar_double_click
                    .check(logical_mouse_x, logical_mouse_y);
                if !bindings.toolbar_double_clicked {
                    let _ = ctx.window.drag_window().map_err(|err| {
                        tracing::error!(error = %err, "failed to drag window");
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
                        engine.pane_stack_close_at(ctx, id, idx);
                        return true;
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
        engine.selection_drag_pos = None;
        engine.selection_autoscroll_last.set(None);
        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        if let Some(pane_state) = tab_bar.panes.get(&tab_bar.state.selected) {
            for stack in pane_state.stacks.values() {
                for pane in &stack.panes {
                    if let Some(pty) = &pane.pty {
                        if copy_on_select && pty.is_selecting.get() && pty.selection.get().active {
                            copy_text = extract_pty_selection(pty);
                        }
                        pty.is_selecting.set(false);
                    }
                }
            }
        }
        if let Some(fp_pty) = engine.floating_pane_pty() {
            if copy_on_select && fp_pty.is_selecting.get() && fp_pty.selection.get().active {
                copy_text = extract_pty_selection(fp_pty);
            }
            fp_pty.is_selecting.set(false);
        }
        if let Some(text) = copy_text
            && !text.is_empty()
            && let Ok(mut clip) = arboard::Clipboard::new()
        {
            let _ = clip.set_text(text);
        }

        let logical_mouse_x = position.x as f32 / ctx.screen.scale_factor;
        let logical_mouse_y = position.y as f32 / ctx.screen.scale_factor;

        let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
        match menu.hit_test(logical_mouse_x, logical_mouse_y) {
            HitObject::ToastAction => {
                let action = engine.toast.as_ref().and_then(|t| t.action.clone());
                engine.hide_toast(ctx);
                match action {
                    Some(crate::gui::render::ToastAction::OpenPath(path)) => {
                        #[cfg(target_os = "macos")]
                        let _ = std::process::Command::new("open").arg(&path).spawn();
                        #[cfg(target_os = "linux")]
                        let _ = std::process::Command::new("xdg-open").arg(&path).spawn();
                    },
                    Some(crate::gui::render::ToastAction::Restart) => {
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
                if let Some(crate::gui::render::ToastAction::OpenPath(path)) = action {
                    #[cfg(target_os = "macos")]
                    let _ = std::process::Command::new("open").arg(&path).spawn();
                    #[cfg(target_os = "linux")]
                    let _ = std::process::Command::new("xdg-open").arg(&path).spawn();
                }
                return true;
            },
            HitObject::MenuAction(action) => {
                let mut dirty = engine.escape(ctx);
                dirty |= ActionHandler::handle(ctx, engine, event_loop, conf_path, action);
                return dirty;
            },
            HitObject::SearchToggleCase => {
                return crate::gui::handlers::SearchHandler::toggle_case(ctx, engine);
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
                menu.set_items(MenuCacheKey::OverflowMenu, MenuItem::overflow_items());
                let (anchor_x, anchor_y) = match bindings.toolbar.position() {
                    crate::manifest::TabBarPosition::Left => {
                        let overflow_right = bindings.toolbar.sidebar_width
                            - bindings.overflow.margin_right
                            + bindings.overflow.size;
                        (
                            (overflow_right - menu.width).max(8.0),
                            bindings.toolbar.height - bindings.overflow.line_gap,
                        )
                    },
                    crate::manifest::TabBarPosition::Bottom => (
                        ctx.screen.logical_width(),
                        (ctx.screen.logical_height() - bindings.toolbar.height - menu.height()
                            + bindings.overflow.line_gap)
                            .max(8.0),
                    ),
                    crate::manifest::TabBarPosition::Top
                    | crate::manifest::TabBarPosition::Right => (
                        ctx.screen.logical_width(),
                        bindings.toolbar.height - bindings.overflow.line_gap,
                    ),
                };
                menu.show(ctx, anchor_x, anchor_y);
                engine.menu_render(ctx);
                true
            },
            HitObject::TabCloseButton(id) => {
                engine.tab_close(ctx, id);
                if engine.tab_is_empty() {
                    close_window(ctx, event_loop);
                }
                true
            },
            HitObject::TabNewButton => {
                engine.tab_create_new_button(ctx);
                true
            },
            HitObject::Toolbar => {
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
            matches!(
                ctx.config.window.context_menu,
                crate::manifest::ContextMenuStyle::Native
            )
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
            let mut dirty = engine.escape(ctx);
            if let Some(action) = crate::gui::native_menu::show_context_menu(ctx, position, &items)
            {
                dirty |= ActionHandler::handle(ctx, engine, event_loop, conf_path, action);
            }
            return dirty;
        }

        let _ = (event_loop, conf_path, position);
        let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
        menu.set_items(cache_key, items)
            .show(ctx, logical_mouse_x, logical_mouse_y);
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

        let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
        match menu.hit_test(logical_mouse_x, logical_mouse_y) {
            HitObject::MenuAction(action) => {
                let mut dirty = engine.escape(ctx);
                dirty |= ActionHandler::handle(ctx, engine, event_loop, conf_path, action);
                return dirty;
            },
            HitObject::SearchToggleCase => {
                return crate::gui::handlers::SearchHandler::toggle_case(ctx, engine);
            },
            HitObject::MenuSplitter => return false,
            HitObject::MenuOutside => (),
            _ => (),
        };

        let tab_hit = {
            let bindings = &mut engine.renderer.chrome.pipeline.bindings;
            bindings.hit_test(logical_mouse_x, logical_mouse_y)
        };

        if let HitObject::Tab(id, pinned) = tab_hit {
            let cache_key = if pinned {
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
                MenuItem::tab_items(id, pinned),
            );
        };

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
            MenuItem::context_items(logical_mouse_x, logical_mouse_y),
        )
    }
}

fn mouse_button_kind(button: &ButtonSource) -> (u8, bool) {
    match button {
        ButtonSource::Mouse(MouseButton::Left) => (0, false),
        ButtonSource::Mouse(MouseButton::Middle) => (1, false),
        ButtonSource::Mouse(MouseButton::Right) => (2, false),
        ButtonSource::Mouse(MouseButton::Back) => (3, false),
        ButtonSource::Mouse(MouseButton::Forward) => (4, false),
        _ => (0, false),
    }
}

/// If `exe` is the main executable inside a macOS `.app` bundle
/// (`.../Foo.app/Contents/MacOS/foo`), returns the `.app` bundle directory.
#[cfg(any(target_os = "macos", test))]
fn macos_app_bundle(exe: &std::path::Path) -> Option<std::path::PathBuf> {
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

/// Persists the current session, spawns a fresh Navix instance with `conf_path`,
/// and cleanly exits the current process.
fn restart_application(
    ctx: &Context,
    engine: &mut Engine,
    event_loop: &dyn ActiveEventLoop,
    conf_path: &str,
) {
    crate::gui::session::save_session(engine);
    let spawn_result = std::env::current_exe().and_then(|exe| {
        #[cfg(target_os = "macos")]
        if let Some(app_bundle) = macos_app_bundle(&exe) {
            return std::process::Command::new("open")
                .arg("-n")
                .arg(&app_bundle)
                .arg("--args")
                .arg("--config")
                .arg(conf_path)
                .spawn();
        }
        std::process::Command::new(&exe)
            .arg("--config")
            .arg(conf_path)
            .spawn()
    });
    match spawn_result {
        Ok(_) => close_window(ctx, event_loop),
        Err(err) => {
            tracing::error!(error = %err, "failed to restart application");
            engine.show_toast(
                ctx,
                "Failed to restart — please restart manually".to_owned(),
                None,
            );
        },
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
