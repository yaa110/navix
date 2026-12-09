use unicode_width::UnicodeWidthChar;

use crate::term::scrollback::{Cell, LINE_NORMAL, ScrollbackBuffer, WIDE_CONT};

pub struct ReflowContext {
    pub cell_buf: Vec<Cell>,
    pub row_buf: Vec<Cell>,
    /// Page-level batch cache — flat row-major cells from the current page.
    pub page_rows: Vec<Cell>,
    pub page_cols: usize,
    pub page_wrapped: Vec<bool>,
    pub page_line_types: Vec<u8>,
}

impl ReflowContext {
    pub fn new(capacity: usize) -> Self {
        Self {
            cell_buf: Vec::with_capacity(capacity),
            row_buf: Vec::with_capacity(capacity),
            page_rows: Vec::new(),
            page_cols: 0,
            page_wrapped: Vec::new(),
            page_line_types: Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        self.cell_buf.clear();
        self.row_buf.clear();
        self.page_rows.clear();
        self.page_cols = 0;
        self.page_wrapped.clear();
        self.page_line_types.clear();
    }
}

pub struct ReflowOutput {
    pub buffer: ScrollbackBuffer,
    pub cursor_row: usize,
    pub cursor_col: usize,
    pub viewport_top: usize,
    pub prompt_start: Option<usize>,
}

/// Ghostty-style logical-line reflow with exact tracked-point mapping.
///
/// Key invariants (following Ghostty's `PageList.resize` / reflow design):
/// 1. Physical rows are grouped into logical lines (`wrapped == true` on continuations).
/// 2. Trailing blank rows strictly below the cursor are treated as screen padding
///    and trimmed rather than turning into spurious blank history on shrink.
/// 3. Within each logical line, trailing blank cells are trimmed — except on the
///    cursor's line, where trimming never removes cells before the cursor column.
/// 4. Cursor and viewport-top positions are tracked cell-by-cell during rewrapping
///    (handling wide-char early wraps accurately) using monotonic absolute row indices
///    so page evictions never desync the tracked points.
/// 5. Line types (DECDWL/DECDHL) are preserved across reflow.
/// 6. When an active semantic prompt (`OSC 133;A` / `P` with redraw enabled) is
///    present at `prompt_start..=old_cursor_row`, history above the prompt is
///    reflowed normally while the active prompt preserves its physical row count
///    so the shell's `SIGWINCH` `CUU` + `ED0` prompt redraw lands on the exact
///    prompt start row without duplicating lines or erasing history.
pub fn reflow(
    buffer: &ScrollbackBuffer,
    new_cols: usize,
    new_rows: usize,
    old_cursor_row: usize,
    old_cursor_col: usize,
    old_viewport_top: usize,
    ctx: &mut ReflowContext,
) -> (ScrollbackBuffer, usize, usize, usize) {
    let out = reflow_with_prompt(
        buffer,
        new_cols,
        new_rows,
        old_cursor_row,
        old_cursor_col,
        old_viewport_top,
        None,
        ctx,
    );
    (out.buffer, out.cursor_row, out.cursor_col, out.viewport_top)
}

#[allow(clippy::too_many_arguments)]
pub fn reflow_with_prompt(
    buffer: &ScrollbackBuffer,
    new_cols: usize,
    new_rows: usize,
    old_cursor_row: usize,
    old_cursor_col: usize,
    old_viewport_top: usize,
    prompt_start: Option<usize>,
    ctx: &mut ReflowContext,
) -> ReflowOutput {
    ctx.reset();
    let new_cols = new_cols.max(1);
    let new_rows = new_rows.max(1);

    let old_len = buffer.len();
    let new_max_rows = buffer.capacity();
    let new = ScrollbackBuffer::new(new_cols, new_rows, new_max_rows);

    if old_len == 0 {
        return ReflowOutput {
            buffer: new,
            cursor_row: 0,
            cursor_col: 0,
            viewport_top: 0,
            prompt_start: None,
        };
    }

    let old_cols = buffer.cols().max(1);

    // Find the last non-blank row (at or after `old_cursor_row`) so trailing
    // empty screen-padding rows below the cursor don't bloat scrollback on shrink.
    let mut effective_old_len = old_len;
    let mut probe_buf = vec![Cell::BLANK; old_cols];
    while effective_old_len > old_cursor_row + 1 {
        let r = effective_old_len - 1;
        if buffer.is_wrapped(r) {
            break;
        }
        if buffer.read_row(r, &mut probe_buf).is_some()
            && probe_buf.iter().all(|c| c.is_blank())
        {
            effective_old_len -= 1;
        } else {
            break;
        }
    }

    // If an active semantic prompt is present on `p_start..=old_cursor_row`,
    // reflow history `0..p_start` normally and preserve the active prompt's
    // physical row count so the shell's SIGWINCH redraw (`CUU` + `ED0`) hits
    // the exact prompt start without duplicating lines or erasing history.
    let active_prompt_start =
        prompt_start.filter(|&p| p <= old_cursor_row && p < effective_old_len);
    let reflow_end = active_prompt_start.unwrap_or(effective_old_len);

    let mut old_row = 0usize;
    let mut total_pushed = 0usize;
    let mut abs_cursor_row = 0usize;
    let mut new_cursor_col = 0usize;
    let mut cursor_found = false;
    let mut abs_viewport_top = 0usize;
    let mut viewport_found = false;

    // Page-level iteration — load one page at a time.
    let mut page_start = 0usize;
    let mut page_loaded = false;

    while old_row < reflow_end {
        let mut page_rows = ctx.page_rows.len().checked_div(ctx.page_cols).unwrap_or(0);

        if !page_loaded || old_row >= page_start + page_rows {
            match buffer.read_page_rows(old_row) {
                Some(pr) => {
                    page_start = pr.start;
                    page_rows = pr.row_count();
                    ctx.page_rows = pr.cells;
                    ctx.page_cols = pr.cols;
                    ctx.page_wrapped = pr.wrapped;
                    ctx.page_line_types = pr.line_types;
                    page_loaded = true;
                },
                None => break,
            }
        }

        let batch_idx = old_row.saturating_sub(page_start);
        if batch_idx >= page_rows {
            page_loaded = false;
            continue;
        }

        // Find the logical line [start, end) starting at `old_row`.
        let start = old_row;
        let mut end = start + 1;
        while end < page_start + page_rows
            && end < reflow_end
            && ctx.page_wrapped[end - page_start]
        {
            end += 1;
        }
        if end >= page_start + page_rows && end < reflow_end && buffer.is_wrapped(end) {
            while end < reflow_end && buffer.is_wrapped(end) {
                end += 1;
            }
        }

        let line_type = ctx
            .page_line_types
            .get(batch_idx)
            .copied()
            .unwrap_or(LINE_NORMAL);

        // Collect all cells for this logical line.
        ctx.cell_buf.clear();
        for r in start..end {
            let batch_off = r.saturating_sub(page_start);
            if page_loaded && batch_off < page_rows && ctx.page_cols > 0 {
                let off = batch_off * ctx.page_cols;
                ctx.cell_buf
                    .extend_from_slice(&ctx.page_rows[off..off + ctx.page_cols]);
            } else {
                buffer.with_row(r, |c| {
                    ctx.cell_buf.extend_from_slice(c);
                });
            }
        }

        let cursor_target = if start <= old_cursor_row && old_cursor_row < end {
            let off = (old_cursor_row - start) * old_cols + old_cursor_col.min(old_cols);
            Some(off.min(ctx.cell_buf.len()))
        } else {
            None
        };

        let vp_target = if start <= old_viewport_top && old_viewport_top < end {
            let off = (old_viewport_top - start) * old_cols;
            Some(off.min(ctx.cell_buf.len()))
        } else {
            None
        };

        // Ghostty trimming rule: strip trailing blanks, but never trim past
        // the cursor's cell offset on the cursor's logical line.
        let min_len = cursor_target.unwrap_or(0).min(ctx.cell_buf.len());
        strip_trailing_blanks_preserving(&mut ctx.cell_buf, min_len);

        let tracked = rewrap_line(
            &ctx.cell_buf,
            new_cols,
            line_type,
            &new,
            &mut ctx.row_buf,
            total_pushed,
            cursor_target,
            vp_target,
        );
        total_pushed += tracked.rows_pushed;

        if let Some((r, c)) = tracked.cursor_pos {
            abs_cursor_row = r;
            new_cursor_col = c;
            cursor_found = true;
        }
        if let Some(r) = tracked.vp_row {
            abs_viewport_top = r;
            viewport_found = true;
        }

        old_row = end;
    }

    let mut abs_prompt_start = None;
    if let Some(p_start) = active_prompt_start {
        abs_prompt_start = Some(total_pushed);
        let prompt_end = old_cursor_row.min(effective_old_len.saturating_sub(1));
        for r in p_start..=prompt_end {
            ctx.row_buf.clear();
            let line_type = if let Some((_, lt)) = buffer.read_row(r, &mut probe_buf) {
                let copy_len = old_cols.min(new_cols);
                ctx.row_buf.extend_from_slice(&probe_buf[..copy_len]);
                // Avoid splitting a wide character across the right edge on shrink.
                if copy_len < old_cols
                    && copy_len > 0
                    && probe_buf[copy_len].ch == WIDE_CONT
                {
                    ctx.row_buf[copy_len - 1] = Cell::BLANK;
                }
                lt
            } else {
                LINE_NORMAL
            };
            flush_rewrap_row(&mut ctx.row_buf, new_cols, line_type, &new, false);
            if r == old_viewport_top {
                abs_viewport_top = total_pushed;
                viewport_found = true;
            }
            if r == old_cursor_row {
                abs_cursor_row = total_pushed;
                new_cursor_col = old_cursor_col.min(new_cols.saturating_sub(1));
                cursor_found = true;
            }
            total_pushed += 1;
        }
    }

    // Account for any old pages evicted if `total_pushed` exceeded `new_max_rows`.
    let final_len = new.len();
    let evicted = total_pushed.saturating_sub(final_len);

    let new_cursor_row = if cursor_found {
        abs_cursor_row
            .saturating_sub(evicted)
            .min(final_len.saturating_sub(1))
    } else {
        final_len.saturating_sub(1)
    };
    let new_viewport_top = if viewport_found {
        abs_viewport_top
            .saturating_sub(evicted)
            .min(final_len.saturating_sub(1))
    } else {
        final_len.saturating_sub(new_rows)
    };
    let new_prompt_start =
        abs_prompt_start.map(|p| p.saturating_sub(evicted).min(final_len.saturating_sub(1)));

    ReflowOutput {
        buffer: new,
        cursor_row: new_cursor_row,
        cursor_col: new_cursor_col.min(new_cols.saturating_sub(1)),
        viewport_top: new_viewport_top,
        prompt_start: new_prompt_start,
    }
}

fn strip_trailing_blanks_preserving(cells: &mut Vec<Cell>, min_len: usize) {
    let mut trim = cells.len();
    while trim > min_len && cells[trim - 1].is_blank() {
        trim -= 1;
    }
    cells.truncate(trim);
}

struct RewrapTracked {
    rows_pushed: usize,
    cursor_pos: Option<(usize, usize)>,
    vp_row: Option<usize>,
}

#[allow(clippy::too_many_arguments)]
fn rewrap_line(
    cells: &[Cell],
    new_cols: usize,
    line_type: u8,
    new: &ScrollbackBuffer,
    row_buf: &mut Vec<Cell>,
    base_abs_row: usize,
    cursor_target: Option<usize>,
    vp_target: Option<usize>,
) -> RewrapTracked {
    let new_cols = new_cols.max(1);
    row_buf.clear();

    let mut cursor_pos = None;
    let mut vp_row = None;

    if cells.is_empty() {
        flush_rewrap_row(row_buf, new_cols, line_type, new, false);
        if cursor_target.is_some() {
            cursor_pos = Some((base_abs_row, 0));
        }
        if vp_target.is_some() {
            vp_row = Some(base_abs_row);
        }
        return RewrapTracked {
            rows_pushed: 1,
            cursor_pos,
            vp_row,
        };
    }

    // Fast path: pure ASCII cells are all width 1 with no WIDE_CONT placeholders.
    if cells.iter().all(|c| c.ch.is_ascii()) {
        let mut rows_pushed = 0usize;
        for (index, chunk) in cells.chunks(new_cols).enumerate() {
            row_buf.clear();
            row_buf.extend_from_slice(chunk);
            flush_rewrap_row(row_buf, new_cols, line_type, new, index > 0);
            rows_pushed += 1;
        }
        if let Some(off) = cursor_target {
            if off < cells.len() {
                cursor_pos = Some((base_abs_row + off / new_cols, off % new_cols));
            } else {
                // Cursor sits right after the last cell.
                let last_row = base_abs_row + rows_pushed.saturating_sub(1);
                let rem = cells.len() % new_cols;
                if rem == 0 {
                    // Pending wrap at the right margin of the last emitted row.
                    cursor_pos = Some((last_row, new_cols.saturating_sub(1)));
                } else {
                    cursor_pos = Some((last_row, rem));
                }
            }
        }
        if let Some(off) = vp_target {
            let clamped = off.min(cells.len().saturating_sub(1));
            vp_row = Some(base_abs_row + clamped / new_cols);
        }
        return RewrapTracked {
            rows_pushed,
            cursor_pos,
            vp_row,
        };
    }

    let mut col = 0usize;
    let mut cell_pos = 0usize;
    let mut rows_pushed = 0usize;

    while cell_pos < cells.len() {
        let cell = cells[cell_pos];

        if cell.ch == WIDE_CONT {
            if cursor_target == Some(cell_pos) && cursor_pos.is_none() {
                cursor_pos = Some((base_abs_row + rows_pushed, col.min(new_cols - 1)));
            }
            if vp_target == Some(cell_pos) && vp_row.is_none() {
                vp_row = Some(base_abs_row + rows_pushed);
            }
            cell_pos += 1;
            continue;
        }

        let followed_by_wide = cells
            .get(cell_pos + 1)
            .is_some_and(|next| next.ch == WIDE_CONT);
        let w = if followed_by_wide || cell.ch.width() == Some(2) {
            2
        } else {
            1
        };

        // Wrap before placing if the character doesn't fit on the current row.
        if col + w > new_cols && !row_buf.is_empty() {
            flush_rewrap_row(row_buf, new_cols, line_type, new, rows_pushed > 0);
            rows_pushed += 1;
            col = 0;
        }

        if cursor_target == Some(cell_pos) {
            cursor_pos = Some((base_abs_row + rows_pushed, col));
        }
        if vp_target == Some(cell_pos) {
            vp_row = Some(base_abs_row + rows_pushed);
        }

        row_buf.push(cell);
        if w == 2 && col + 1 < new_cols {
            row_buf.push(Cell {
                ch: WIDE_CONT,
                ..cell
            });
            col += 2;
        } else {
            col += 1;
        }
        cell_pos += 1;
    }

    if cursor_target.is_some() && cursor_pos.is_none() {
        let c = if col >= new_cols {
            new_cols.saturating_sub(1)
        } else {
            col
        };
        cursor_pos = Some((base_abs_row + rows_pushed, c));
    }
    if vp_target.is_some() && vp_row.is_none() {
        vp_row = Some(base_abs_row + rows_pushed);
    }

    flush_rewrap_row(row_buf, new_cols, line_type, new, rows_pushed > 0);
    rows_pushed += 1;

    RewrapTracked {
        rows_pushed,
        cursor_pos,
        vp_row,
    }
}

fn flush_rewrap_row(
    row: &mut Vec<Cell>,
    cols: usize,
    line_type: u8,
    new: &ScrollbackBuffer,
    wrapped: bool,
) {
    while row.len() < cols {
        row.push(Cell::BLANK);
    }
    let idx = new.push_row(&row[..cols], wrapped);
    if line_type != LINE_NORMAL {
        new.set_line_type(idx, line_type);
    }
    row.clear();
}
