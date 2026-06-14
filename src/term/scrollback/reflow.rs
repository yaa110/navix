use unicode_width::UnicodeWidthChar;

use crate::term::scrollback::{Cell, ScrollbackBuffer};

pub struct ReflowContext {
    pub cell_buf: Vec<Cell>,
    pub row_buf: Vec<Cell>,
    /// Page-level batch cache — holds rows from the current page.
    pub page_rows: Vec<Vec<Cell>>,
    pub page_wrapped: Vec<bool>,
    pub page_line_types: Vec<u8>,
}

impl ReflowContext {
    pub fn new(capacity: usize) -> Self {
        Self {
            cell_buf: Vec::with_capacity(capacity),
            row_buf: Vec::with_capacity(capacity),
            page_rows: Vec::new(),
            page_wrapped: Vec::new(),
            page_line_types: Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        self.cell_buf.clear();
        self.row_buf.clear();
        self.page_rows.clear();
        self.page_wrapped.clear();
        self.page_line_types.clear();
    }
}

/// Batch-reflow the scrollback buffer.
///
/// Reads rows **page-by-page** (64 rows per lock acquisition) instead of
/// row-by-row, avoiding O(N) Mutex contention and O(N × pages) VecDeque
/// scans.
pub fn reflow(
    buffer: &ScrollbackBuffer,
    new_cols: usize,
    new_rows: usize,
    old_cursor_row: usize,
    old_cursor_col: usize,
    old_viewport_top: usize,
    ctx: &mut ReflowContext,
) -> (ScrollbackBuffer, usize, usize, usize) {
    ctx.reset();

    let old_len = buffer.len();
    let new_max_rows = buffer.capacity();
    let new = ScrollbackBuffer::new(new_cols, new_rows, new_max_rows);

    if old_len == 0 {
        return (new, 0, 0, 0);
    }

    let old_cols = buffer.cols();
    let mut old_row = 0usize;
    let mut new_cursor_row = 0usize;
    let mut new_cursor_col = 0usize;
    let mut new_viewport_top = 0usize;

    // Page-level iteration — load one page at a time.
    let mut page_start = 0usize; // logical row where the current page begins
    let mut page_loaded = false;

    while old_row < old_len {
        // Load the next page if needed.
        if !page_loaded || old_row >= page_start + ctx.page_rows.len() {
            match buffer.read_page_rows(old_row) {
                Some(pr) => {
                    ctx.page_rows = pr.cells;
                    ctx.page_wrapped = pr.wrapped;
                    ctx.page_line_types = pr.line_types;
                    page_start = pr.start;
                    page_loaded = true;
                },
                None => break,
            }
        }

        let batch_idx = old_row - page_start;
        if batch_idx >= ctx.page_rows.len() {
            // Should not happen, but protect against page boundary issues.
            page_loaded = false;
            continue;
        }

        // Find the logical line starting at old_row.
        let start = old_row;
        let mut end = start + 1;
        // Within the current page...
        while end < page_start + ctx.page_rows.len()
            && end < old_len
            && ctx.page_wrapped[end - page_start]
        {
            end += 1;
        }
        // If the logical line might extend beyond this page, fall back to
        // per-row `is_wrapped` calls for safety.
        if end >= page_start + ctx.page_rows.len() && end < old_len && buffer.is_wrapped(end) {
            while end < old_len && buffer.is_wrapped(end) {
                end += 1;
            }
        }

        // Collect all cells for this logical line.
        ctx.cell_buf.clear();
        for r in start..end {
            let batch_off = r - page_start;
            if page_loaded && batch_off < ctx.page_rows.len() {
                ctx.cell_buf.extend_from_slice(&ctx.page_rows[batch_off]);
            } else {
                // Cross-page fallback — reads the row individually (rare).
                buffer.with_row(r, |c| {
                    ctx.cell_buf.extend_from_slice(c);
                });
            }
        }

        strip_trailing_blanks(&mut ctx.cell_buf);

        let first_new_row = rewrap_line(&ctx.cell_buf, new_cols, &new, &mut ctx.row_buf);

        if old_row <= old_cursor_row && old_cursor_row < end {
            let cursor_offset_in_line = old_cursor_row - start;
            let cursor_cell_in_line = cursor_offset_in_line * old_cols + old_cursor_col;
            new_cursor_row = first_new_row + cursor_cell_in_line / new_cols;
            new_cursor_col = cursor_cell_in_line % new_cols;
        }

        if old_row <= old_viewport_top && old_viewport_top < end {
            let vp_offset_in_line = old_viewport_top - start;
            let vp_cell_in_line = vp_offset_in_line * old_cols;
            new_viewport_top = first_new_row + vp_cell_in_line / new_cols;
        }

        old_row = end;
    }

    (new, new_cursor_row, new_cursor_col, new_viewport_top)
}

fn strip_trailing_blanks(cells: &mut Vec<Cell>) {
    let mut trim = cells.len();
    while trim > 0 && cells[trim - 1].is_blank() {
        trim -= 1;
    }
    cells.truncate(trim);
}

fn rewrap_line(
    cells: &[Cell],
    new_cols: usize,
    new: &ScrollbackBuffer,
    row_buf: &mut Vec<Cell>,
) -> usize {
    let first_row = new.len();
    row_buf.clear();
    let mut col = 0usize;
    let mut cell_pos = 0usize;
    let mut rows_written = 0usize;

    while cell_pos < cells.len() {
        let cell = cells[cell_pos];

        if cell.ch == '\u{FFFF}' {
            cell_pos += 1;
            continue;
        }

        let w = match cell.ch.width() {
            Some(2) => 2,
            _ => 1,
        };

        if col + w > new_cols && !row_buf.is_empty() {
            flush_rewrap_row(row_buf, new_cols, new, rows_written > 0);
            rows_written += 1;
            col = 0;
        }

        if w == 2 && col + 1 == new_cols && !row_buf.is_empty() {
            flush_rewrap_row(row_buf, new_cols, new, rows_written > 0);
            rows_written += 1;
            col = 0;
        }

        row_buf.push(cell);
        if w == 2 && col + 1 < new_cols {
            row_buf.push(Cell {
                ch: '\u{FFFF}',
                ..cell
            });
        }
        col += w;
        cell_pos += 1;
    }

    flush_rewrap_row(row_buf, new_cols, new, rows_written > 0);
    first_row
}

fn flush_rewrap_row(row: &mut Vec<Cell>, cols: usize, new: &ScrollbackBuffer, wrapped: bool) {
    while row.len() < cols {
        row.push(Cell::BLANK);
    }
    new.push_row(&row[..cols], wrapped);
    row.clear();
}
