use std::sync::Arc;

use crate::term::{
    cell::{Cell, WIDE_CONT, char_col_width},
    scrollback::ScrollbackBuffer,
};

/// A fixed-size grid used for the alternate screen (smcup / rmcup).
///
/// No scrollback history — only `rows` visible rows.  This lives on the
/// worker thread exclusively so no synchronisation is required.
pub struct AlternateScreen {
    cells: Box<[Cell]>,
    pub cols: usize,
    pub rows: usize,
    pub cursor_col: usize,
    pub cursor_row: usize,
    pub saved_col: usize,
    pub saved_row: usize,
    pub scroll_region_top: usize,
    pub scroll_region_bottom: usize,
    pub margin_left: usize,
    pub margin_right: usize,
    pub use_margins: bool,
    pub protect_mode: bool,
    tab_stops: Box<[u64]>,
    tab_stops_len: usize,
}

impl AlternateScreen {
    pub fn new(cols: usize, rows: usize) -> Self {
        let tabs = cols.div_ceil(64).max(1);
        let mut tab_stops = vec![0u64; tabs].into_boxed_slice();
        for c in (8..cols).step_by(8) {
            tab_stops[c >> 6] |= 1 << (c & 63);
        }
        Self {
            cells: vec![Cell::BLANK; cols * rows].into_boxed_slice(),
            cols,
            rows,
            cursor_col: 0,
            cursor_row: 0,
            saved_col: 0,
            saved_row: 0,
            scroll_region_top: 0,
            scroll_region_bottom: rows.saturating_sub(1),
            margin_left: 0,
            margin_right: cols.saturating_sub(1),
            use_margins: false,
            protect_mode: false,
            tab_stops,
            tab_stops_len: cols,
        }
    }

    #[inline]
    fn idx(&self, col: usize, row: usize) -> usize {
        row * self.cols + col
    }

    #[inline]
    pub fn get(&self, col: usize, row: usize) -> &Cell {
        &self.cells[self.idx(col, row)]
    }

    #[inline]
    pub fn set(&mut self, col: usize, row: usize, cell: Cell) {
        let i = self.idx(col, row);
        self.cells[i] = cell;
    }

    #[inline]
    pub fn row(&self, row: usize) -> &[Cell] {
        let s = self.idx(0, row);
        &self.cells[s..s + self.cols]
    }

    #[inline]
    pub fn row_mut(&mut self, row: usize) -> &mut [Cell] {
        let s = self.idx(0, row);
        &mut self.cells[s..s + self.cols]
    }

    pub fn advance_cursor(&mut self, cell: Cell) {
        let col = self.cursor_col;
        if col >= self.cols {
            return;
        }
        let w = char_col_width(cell.ch);
        self.set(col, self.cursor_row, cell);
        if w == 2 && col + 1 < self.cols {
            self.set(
                col + 1,
                self.cursor_row,
                Cell {
                    ch: WIDE_CONT,
                    ..cell
                },
            );
        }
        self.cursor_col = (col + w).min(self.cols);
    }

    pub fn backspace(&mut self) {
        self.cursor_col = self.cursor_col.saturating_sub(1);
    }

    pub fn tab_next(&mut self) {
        let col = self.cursor_col + 1;
        if col >= self.tab_stops_len {
            self.cursor_col = self.cols.saturating_sub(1);
            return;
        }
        let word_idx = col >> 6;
        let bit_start = col & 63;
        let word = self.tab_stops[word_idx] & (!0u64 << bit_start);
        if word != 0 {
            self.cursor_col = (word_idx << 6) | word.trailing_zeros() as usize;
            return;
        }
        for (&w, wi) in self.tab_stops[word_idx + 1..].iter().zip(word_idx + 1..) {
            if w != 0 {
                self.cursor_col = (wi << 6) | w.trailing_zeros() as usize;
                return;
            }
        }
        self.cursor_col = self.cols.saturating_sub(1);
    }

    pub fn tab_clear(&mut self, mode: u16) {
        match mode {
            0 => {
                let col = self.cursor_col;
                if col < self.tab_stops_len {
                    self.tab_stops[col >> 6] &= !(1 << (col & 63));
                }
            },
            3 => {
                for w in self.tab_stops.iter_mut() {
                    *w = 0;
                }
            },
            _ => {},
        }
    }

    pub fn tab_set(&mut self) {
        let col = self.cursor_col;
        if col < self.tab_stops_len {
            self.tab_stops[col >> 6] |= 1 << (col & 63);
        }
    }

    pub fn tab_prev(&mut self) {
        if self.cursor_col == 0 {
            return;
        }
        let col = self.cursor_col - 1;
        let word_idx = col >> 6;
        let bit_start = col & 63;
        let word = self.tab_stops[word_idx] & ((1u64 << (bit_start + 1)) - 1);
        if word != 0 {
            self.cursor_col = (word_idx << 6) | (63 - word.leading_zeros() as usize);
            return;
        }
        for i in (0..word_idx).rev() {
            let w = self.tab_stops[i];
            if w != 0 {
                self.cursor_col = (i << 6) | (63 - w.leading_zeros() as usize);
                return;
            }
        }
    }

    pub fn newline(&mut self) {
        let bottom = self.scroll_region_bottom.min(self.rows.saturating_sub(1));
        if self.cursor_row >= bottom {
            self.scroll_up(1);
        } else {
            self.cursor_row += 1;
        }
    }

    pub fn carriage_return(&mut self) {
        self.cursor_col = 0;
    }

    pub fn move_cursor_col(&mut self, col: usize) {
        self.cursor_col = col.min(self.cols.saturating_sub(1));
    }

    pub fn erase_chars(&mut self, n: usize) {
        let col = self.cursor_col;
        let end = (col + n).min(self.cols);
        let row = self.cursor_row;
        for c in col..end {
            self.set(c, row, Cell::BLANK);
        }
    }

    pub fn erase_line(&mut self, mode: u16) {
        let col = self.cursor_col;
        let row = self.cursor_row;
        match mode {
            0 => {
                for c in col..self.cols {
                    self.set(c, row, Cell::BLANK);
                }
            },
            1 => {
                for c in 0..=col {
                    self.set(c, row, Cell::BLANK);
                }
            },
            _ => self.row_mut(row).fill(Cell::BLANK),
        }
    }

    pub fn erase_display(&mut self, mode: u16) {
        let row = self.cursor_row;
        match mode {
            0 => {
                self.erase_line(0);
                for r in (row + 1)..self.rows {
                    self.row_mut(r).fill(Cell::BLANK);
                }
            },
            1 => {
                self.erase_line(1);
                for r in 0..row {
                    self.row_mut(r).fill(Cell::BLANK);
                }
            },
            2 => {
                for r in 0..self.rows {
                    self.row_mut(r).fill(Cell::BLANK);
                }
            },
            3 => {
                self.cells.fill(Cell::BLANK);
            },
            _ => {},
        }
    }

    pub fn scroll_up(&mut self, n: usize) {
        let top = self.scroll_region_top;
        let bottom = self.scroll_region_bottom.min(self.rows.saturating_sub(1));
        let count = n.min(bottom.saturating_sub(top).wrapping_add(1));
        if count == 0 {
            return;
        }
        let width = self.cols;
        let cell_size = std::mem::size_of::<Cell>();
        unsafe {
            let dst = self.cells.as_mut_ptr().add(top * width);
            let src = self.cells.as_ptr().add((top + count) * width);
            let bytes = (bottom + 1 - top - count) * width * cell_size;
            if bytes > 0 {
                std::ptr::copy(src, dst, bytes);
            }
        }
        for r in (bottom + 1).saturating_sub(count)..=bottom {
            self.row_mut(r).fill(Cell::BLANK);
        }
    }

    pub fn scroll_down(&mut self, n: usize) {
        let top = self.scroll_region_top;
        let bottom = self.scroll_region_bottom.min(self.rows.saturating_sub(1));
        let count = n.min(bottom.saturating_sub(top).wrapping_add(1));
        if count == 0 {
            return;
        }
        let width = self.cols;
        let cell_size = std::mem::size_of::<Cell>();
        unsafe {
            let dst = self.cells.as_mut_ptr().add((top + count) * width);
            let src = self.cells.as_ptr().add(top * width);
            let bytes = (bottom + 1 - top - count) * width * cell_size;
            if bytes > 0 {
                std::ptr::copy(src, dst, bytes);
            }
        }
        for r in top..top + count {
            self.row_mut(r).fill(Cell::BLANK);
        }
    }

    pub fn insert_lines(&mut self, n: usize) {
        let _top = self.scroll_region_top;
        let bottom = self.scroll_region_bottom.min(self.rows.saturating_sub(1));
        let cursor = self.cursor_row;
        let count = n.min(bottom.saturating_sub(cursor).wrapping_add(1));
        if count == 0 {
            return;
        }
        let width = self.cols;
        let cell_size = std::mem::size_of::<Cell>();
        let shift_start = cursor;
        let shift_end = bottom + 1 - count;
        if shift_end > shift_start {
            unsafe {
                let dst = self.cells.as_mut_ptr().add((shift_start + count) * width);
                let src = self.cells.as_ptr().add(shift_start * width);
                let bytes = (shift_end - shift_start) * width * cell_size;
                if bytes > 0 {
                    std::ptr::copy(src, dst, bytes);
                }
            }
        }
        for r in 0..count {
            self.row_mut(shift_start + r).fill(Cell::BLANK);
        }
    }

    pub fn delete_lines(&mut self, n: usize) {
        let bottom = self.scroll_region_bottom.min(self.rows.saturating_sub(1));
        let cursor = self.cursor_row;
        let count = n.min(bottom.saturating_sub(cursor).wrapping_add(1));
        if count == 0 {
            return;
        }
        let width = self.cols;
        let cell_size = std::mem::size_of::<Cell>();
        let shift_start = cursor + count;
        if shift_start <= bottom {
            unsafe {
                let dst = self.cells.as_mut_ptr().add(cursor * width);
                let src = self.cells.as_ptr().add(shift_start * width);
                let bytes = (bottom + 1 - shift_start) * width * cell_size;
                if bytes > 0 {
                    std::ptr::copy(src, dst, bytes);
                }
            }
        }
        for r in (bottom + 1).saturating_sub(count)..=bottom {
            self.row_mut(r).fill(Cell::BLANK);
        }
    }

    pub fn insert_chars(&mut self, n: usize) {
        let col = self.cursor_col;
        let avail = self.cols.saturating_sub(col);
        let count = n.min(avail);
        if count == 0 {
            return;
        }
        let shift = self.cols - col - count;
        if shift > 0 {
            let row = self.cursor_row;
            self.row_mut(row).copy_within(col..col + shift, col + count);
        }
        for c in col..col + count {
            self.set(c, self.cursor_row, Cell::BLANK);
        }
    }

    pub fn delete_chars(&mut self, n: usize) {
        let col = self.cursor_col;
        let avail = self.cols.saturating_sub(col);
        let count = n.min(avail);
        if count == 0 {
            return;
        }
        let shift = self.cols - col - count;
        if shift > 0 {
            let row = self.cursor_row;
            self.row_mut(row)
                .copy_within(col + count..col + count + shift, col);
        }
        for c in (self.cols - count)..self.cols {
            self.set(c, self.cursor_row, Cell::BLANK);
        }
    }

    pub fn set_scroll_region(&mut self, top: usize, bottom: usize) {
        self.scroll_region_top = top.min(self.rows.saturating_sub(1));
        self.scroll_region_bottom = bottom.min(self.rows.saturating_sub(1));
        if self.scroll_region_top > self.scroll_region_bottom {
            self.scroll_region_top = 0;
            self.scroll_region_bottom = self.rows.saturating_sub(1);
        }
    }

    pub fn save_cursor(&mut self) {
        self.saved_col = self.cursor_col;
        self.saved_row = self.cursor_row;
    }

    pub fn restore_cursor(&mut self) {
        self.cursor_col = self.saved_col.min(self.cols.saturating_sub(1));
        self.cursor_row = self.saved_row.min(self.rows.saturating_sub(1));
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        self.cols = cols;
        self.rows = rows;
        self.cells = vec![Cell::BLANK; cols * rows].into_boxed_slice();
        self.cursor_col = self.cursor_col.min(cols.saturating_sub(1));
        self.cursor_row = self.cursor_row.min(rows.saturating_sub(1));
        self.saved_col = self.saved_col.min(cols.saturating_sub(1));
        self.saved_row = self.saved_row.min(rows.saturating_sub(1));
        self.scroll_region_top = 0;
        self.scroll_region_bottom = rows.saturating_sub(1);
        self.margin_left = 0;
        self.margin_right = cols.saturating_sub(1);
        self.use_margins = false;
        self.protect_mode = false;
        let tabs = cols.div_ceil(64).max(1);
        self.tab_stops = vec![0u64; tabs].into_boxed_slice();
        self.tab_stops_len = cols;
        for c in (8..cols).step_by(8) {
            self.tab_stops[c >> 6] |= 1 << (c & 63);
        }
    }

    pub fn alignment_test(&mut self) {
        self.cells.fill(Cell {
            ch: 'E',
            ..Cell::BLANK
        });
    }
}

/// Manages the terminal's data model: main scrollback, alternate screen,
/// cursor state, scroll regions, and viewport.
pub struct TerminalGrid {
    pub scrollback: Arc<ScrollbackBuffer>,
    pub alt: AlternateScreen,
    pub is_alt: bool,

    pub cursor_col: usize,
    pub cursor_row: usize,

    /// Cursor saved by DECSC/DECRC or ANSI s/u.
    pub saved_col: usize,
    pub saved_row: usize,

    /// Cursor in main screen saved before entering alt screen.
    saved_main_col: usize,
    saved_main_row: usize,

    /// Scroll region (0-based, inclusive) for both screens.
    pub scroll_region_top: usize,
    pub scroll_region_bottom: usize,

    /// Left/right margins (0-based, inclusive). Active when use_margins is set.
    pub margin_left: usize,
    pub margin_right: usize,
    pub use_margins: bool,

    pub cols: usize,
    pub rows: usize,
    pub cell_width: f32,
    pub cell_height: f32,

    pub viewport_top: usize,

    /// Synchronized output: buffered updates pending batch flush.
    pub sync_buffer: Vec<u8>,
    pub sync_output: bool,
}

impl TerminalGrid {
    pub fn new(
        cols: usize,
        rows: usize,
        cell_width: f32,
        cell_height: f32,
        scrollback_capacity: usize,
    ) -> Self {
        let sb = Arc::new(ScrollbackBuffer::new(cols, scrollback_capacity));
        let alt = AlternateScreen::new(cols, rows);
        Self {
            scrollback: sb,
            alt,
            is_alt: false,
            cursor_col: 0,
            cursor_row: 0,
            saved_col: 0,
            saved_row: 0,
            saved_main_col: 0,
            saved_main_row: 0,
            scroll_region_top: 0,
            scroll_region_bottom: rows.saturating_sub(1),
            margin_left: 0,
            margin_right: cols.saturating_sub(1),
            use_margins: false,
            cols,
            rows,
            cell_width,
            cell_height,
            viewport_top: 0,
            sync_buffer: Vec::new(),
            sync_output: false,
        }
    }

    /// Returns the number of rows in the currently active screen.
    #[inline]
    pub fn active_rows(&self) -> usize {
        if self.is_alt {
            self.alt.rows
        } else {
            self.rows
        }
    }

    /// Makes sure at least one row exists (main screen) and the cursor
    /// row is valid.
    pub fn ensure_row(&mut self) {
        if self.is_alt {
            return;
        }
        if self.scrollback.len() == 0 {
            self.scrollback.push_blank();
            self.cursor_row = 0;
            return;
        }
        let needed = self
            .cursor_row
            .saturating_sub(self.scrollback.len().saturating_sub(1));
        if needed > 0 {
            self.scrollback.push_blanks(needed);
        }
    }

    /// Syncs the viewport so that the bottom of the scrollback is visible.
    pub fn sync_viewport(&mut self) {
        if self.is_alt {
            return;
        }
        let sb_len = self.scrollback.len();
        self.viewport_top = sb_len.saturating_sub(self.rows);
    }

    /// Places a cell at cursor with known character width.
    #[inline]
    pub fn place_cell(&mut self, cell: Cell, w: usize) {
        self.ensure_row();
        if self.is_alt {
            let c = self.alt.cursor_col;
            if w == 2 && c + 1 >= self.alt.cols {
                self.alt.carriage_return();
                self.alt.newline();
            }
            self.alt.advance_cursor(cell);
            self.cursor_col = self.alt.cursor_col;
            self.cursor_row = self.alt.cursor_row;
            if self.alt.cursor_col >= self.alt.cols {
                self.alt.cursor_col = 0;
                self.alt.newline();
                self.cursor_col = self.alt.cursor_col;
                self.cursor_row = self.alt.cursor_row;
            }
        } else {
            let c = self.cursor_col;
            if c >= self.cols {
                self.scrollback.set_wrapped(self.cursor_row, true);
                self.cursor_row = self.scrollback.push_blank();
                self.cursor_col = 0;
            }
            let wc = self.cursor_col;
            let wr = self.cursor_row;
            unsafe {
                let row = self.scrollback.row_raw_mut(wr);
                row[wc] = cell;
                if w == 2 && wc + 1 < self.cols {
                    row[wc + 1] = Cell {
                        ch: WIDE_CONT,
                        ..cell
                    };
                }
            }
            self.cursor_col = (wc + w).min(self.cols);
            if self.cursor_col >= self.cols {
                self.scrollback.set_wrapped(wr, true);
                self.cursor_row = self.scrollback.push_blank();
                self.cursor_col = 0;
            }
        }
    }

    /// Writes a single ASCII character directly at cursor.
    /// The hot path for `print_bulk`. No width check (always 1), no
    /// function-call overhead per char.
    #[inline]
    pub fn write_ascii(&mut self, ch: char, fg: u32, bg: u32, flags: u16, ul: u32) {
        debug_assert!(ch as u32 <= 0x7f);
        self.ensure_row();
        if self.is_alt {
            let c = self.alt.cursor_col;
            if c >= self.alt.cols {
                self.alt.carriage_return();
                self.alt.newline();
            }
            self.alt.set(
                self.alt.cursor_col,
                self.alt.cursor_row,
                Cell {
                    ch,
                    fg,
                    bg,
                    flags,
                    suffix: '\0',
                    underline_color: ul,
                },
            );
            self.alt.cursor_col += 1;
            self.cursor_col = self.alt.cursor_col;
            self.cursor_row = self.alt.cursor_row;
            if self.alt.cursor_col >= self.alt.cols {
                self.alt.cursor_col = 0;
                self.alt.newline();
                self.cursor_col = self.alt.cursor_col;
                self.cursor_row = self.alt.cursor_row;
            }
        } else {
            let c = self.cursor_col;
            if c >= self.cols {
                self.scrollback.set_wrapped(self.cursor_row, true);
                self.cursor_row = self.scrollback.push_blank();
                self.cursor_col = 0;
            }
            let wc = self.cursor_col;
            let wr = self.cursor_row;
            unsafe {
                let row = self.scrollback.row_raw_mut(wr);
                *row.get_unchecked_mut(wc) = Cell {
                    ch,
                    fg,
                    bg,
                    flags,
                    suffix: '\0',
                    underline_color: ul,
                };
            }
            self.cursor_col = wc + 1;
            if self.cursor_col >= self.cols {
                self.scrollback.set_wrapped(wr, true);
                self.cursor_row = self.scrollback.push_blank();
                self.cursor_col = 0;
            }
        }
    }

    /// Bulk-write `n` blank rows. Single atomic metadata update at the end.
    pub fn push_blanks(&mut self, n: usize) {
        self.scrollback.push_blanks(n);
    }

    pub fn newline(&mut self) {
        if self.is_alt {
            self.alt.newline();
            self.cursor_col = self.alt.cursor_col;
            self.cursor_row = self.alt.cursor_row;
        } else {
            self.cursor_col = 0;
            let sb_len = self.scrollback.len();
            let viewport_start = sb_len.saturating_sub(self.rows);
            let region_bottom = (viewport_start
                + self.scroll_region_bottom.min(self.rows.saturating_sub(1)))
            .min(sb_len.saturating_sub(1));
            if self.cursor_row >= region_bottom {
                self.cursor_row = self.scrollback.push_blank();
            } else {
                self.cursor_row += 1;
            }
        }
    }

    pub fn carriage_return(&mut self) {
        self.cursor_col = 0;
        if self.is_alt {
            self.alt.cursor_col = 0;
        }
    }

    pub fn backspace(&mut self) {
        self.cursor_col = self.cursor_col.saturating_sub(1);
        if self.is_alt {
            self.alt.cursor_col = self.cursor_col;
        }
    }

    pub fn tab_next(&mut self) {
        if self.is_alt {
            self.alt.tab_next();
            self.cursor_col = self.alt.cursor_col;
        } else {
            let col = self.cursor_col;
            for c in (col + 1)..self.cols {
                if c % 8 == 0 {
                    self.cursor_col = c;
                    return;
                }
            }
            self.cursor_col = self.cols.saturating_sub(1);
        }
    }

    pub fn tab_clear(&mut self, mode: u16) {
        if self.is_alt {
            self.alt.tab_clear(mode);
        }
    }

    pub fn tab_set(&mut self) {
        if self.is_alt {
            self.alt.tab_set();
        }
    }

    pub fn tab_prev(&mut self) {
        if self.is_alt {
            self.alt.tab_prev();
            self.cursor_col = self.alt.cursor_col;
        } else {
            if self.cursor_col == 0 {
                return;
            }
            let mut col = self.cursor_col;
            loop {
                col -= 1;
                if col == 0 || col % 8 == 0 {
                    self.cursor_col = col;
                    return;
                }
            }
        }
    }

    pub fn erase_chars(&mut self, n: usize) {
        if self.is_alt {
            self.alt.erase_chars(n);
            return;
        }
        self.ensure_row();
        let row_idx = self.cursor_row;
        let col = self.cursor_col;
        let end = (col + n).min(self.cols);
        let row = unsafe { self.scrollback.row_raw_mut(row_idx) };
        row[col..end].fill(Cell::BLANK);
    }

    pub fn erase_line(&mut self, mode: u16) {
        if self.is_alt {
            self.alt.erase_line(mode);
            return;
        }
        self.ensure_row();
        let row_idx = self.cursor_row;
        let col = self.cursor_col;
        let row = unsafe { self.scrollback.row_raw_mut(row_idx) };
        match mode {
            0 => row[col..].fill(Cell::BLANK),
            1 => row[..=col.min(self.cols - 1)].fill(Cell::BLANK),
            _ => row.fill(Cell::BLANK),
        }
    }

    pub fn erase_display(&mut self, mode: u16) {
        if self.is_alt {
            self.alt.erase_display(mode);
            return;
        }
        self.erase_line(mode);
        let len = self.scrollback.len();
        let cur_row = self.cursor_row;
        match mode {
            0 => {
                for r in (cur_row + 1)..len {
                    unsafe {
                        self.scrollback.row_raw_mut(r).fill(Cell::BLANK);
                    }
                }
            },
            1 => {
                for r in 0..cur_row {
                    unsafe {
                        self.scrollback.row_raw_mut(r).fill(Cell::BLANK);
                    }
                }
            },
            2 => {
                for r in 0..len {
                    unsafe {
                        self.scrollback.row_raw_mut(r).fill(Cell::BLANK);
                    }
                }
            },
            3 => {
                for r in 0..len {
                    unsafe {
                        self.scrollback.row_raw_mut(r).fill(Cell::BLANK);
                    }
                }
                self.scrollback.clear_history();
            },
            _ => {},
        }
    }

    pub fn scroll_up(&mut self, n: usize) {
        let count = n.max(1);
        if self.is_alt {
            self.alt.scroll_up(count);
            self.cursor_col = self.alt.cursor_col;
            self.cursor_row = self.alt.cursor_row;
            return;
        }
        let sb_len = self.scrollback.len();
        let viewport_start = sb_len.saturating_sub(self.rows);
        let region_bottom = (viewport_start
            + self.scroll_region_bottom.min(self.rows.saturating_sub(1)))
        .min(sb_len.saturating_sub(1));
        for _ in 0..count {
            if self.cursor_row >= region_bottom {
                self.cursor_row = self.scrollback.push_blank();
            } else {
                self.cursor_row += 1;
            }
        }
    }

    pub fn scroll_down(&mut self, n: usize) {
        let count = n.max(1);
        if self.is_alt {
            self.alt.scroll_down(count);
            self.cursor_col = self.alt.cursor_col;
            self.cursor_row = self.alt.cursor_row;
            return;
        }
        self.cursor_row = self.cursor_row.saturating_sub(count);
    }

    pub fn insert_lines(&mut self, n: usize) {
        if self.is_alt {
            self.alt.insert_lines(n);
            self.cursor_col = 0;
            self.cursor_row = self.alt.cursor_row;
            return;
        }
        let count = n.max(1);
        let top = self.scroll_region_top;
        let bottom = self.scroll_region_bottom.min(self.rows.saturating_sub(1));
        let sb_len = self.scrollback.len();
        let viewport_start = sb_len.saturating_sub(self.rows);
        let region_top = (viewport_start + top).min(sb_len.saturating_sub(1));
        let region_bottom = (viewport_start + bottom).min(sb_len.saturating_sub(1));
        if self.cursor_row < region_top || self.cursor_row > region_bottom {
            return;
        }
        let shift_count = count.min(
            region_bottom
                .saturating_sub(self.cursor_row)
                .wrapping_add(1),
        );
        self.scrollback.push_blanks(shift_count);
        self.cursor_col = 0;
    }

    pub fn delete_lines(&mut self, n: usize) {
        if self.is_alt {
            self.alt.delete_lines(n);
            self.cursor_col = 0;
            self.cursor_row = self.alt.cursor_row;
            return;
        }
        let count = n.max(1);
        let bottom = self.scroll_region_bottom.min(self.rows.saturating_sub(1));
        let sb_len = self.scrollback.len();
        let viewport_start = sb_len.saturating_sub(self.rows);
        let region_bottom = (viewport_start + bottom).min(sb_len.saturating_sub(1));
        if self.cursor_row > region_bottom {
            return;
        }
        let del_count = count.min(
            region_bottom
                .saturating_sub(self.cursor_row)
                .wrapping_add(1),
        );
        let end = (self.cursor_row + del_count).min(sb_len);
        for r in self.cursor_row..end {
            unsafe {
                self.scrollback.row_raw_mut(r).fill(Cell::BLANK);
            }
        }
        self.cursor_col = 0;
    }

    pub fn insert_chars(&mut self, n: usize) {
        if self.is_alt {
            self.alt.insert_chars(n);
            self.cursor_col = self.alt.cursor_col;
            return;
        }
        self.ensure_row();
        let col = self.cursor_col;
        let count = n.min(self.cols.saturating_sub(col));
        if count == 0 {
            return;
        }
        let shift = self.cols - col - count;
        let row_idx = self.cursor_row;
        let row = unsafe { self.scrollback.row_raw_mut(row_idx) };
        if shift > 0 {
            row.copy_within(col..col + shift, col + count);
        }
        row[col..col + count].fill(Cell::BLANK);
    }

    pub fn delete_chars(&mut self, n: usize) {
        if self.is_alt {
            self.alt.delete_chars(n);
            self.cursor_col = self.alt.cursor_col;
            return;
        }
        self.ensure_row();
        let col = self.cursor_col;
        let count = n.min(self.cols.saturating_sub(col));
        if count == 0 {
            return;
        }
        let shift = self.cols - col - count;
        let row_idx = self.cursor_row;
        let row = unsafe { self.scrollback.row_raw_mut(row_idx) };
        if shift > 0 {
            row.copy_within(col + count.., col);
        }
        row[self.cols - count..].fill(Cell::BLANK);
    }

    pub fn save_cursor(&mut self) {
        self.saved_col = self.cursor_col;
        self.saved_row = self.cursor_row;
        if self.is_alt {
            self.alt.save_cursor();
        }
    }

    pub fn restore_cursor(&mut self) {
        self.cursor_col = self.saved_col;
        self.cursor_row = self.saved_row;
        if self.is_alt {
            self.alt.restore_cursor();
        } else {
            self.ensure_row();
            if self.cursor_row >= self.scrollback.len() {
                self.cursor_row = self.scrollback.len().saturating_sub(1);
            }
        }
    }

    pub fn enter_alt(&mut self) {
        if self.is_alt {
            return;
        }
        self.saved_main_col = self.cursor_col;
        self.saved_main_row = self.cursor_row;
        self.is_alt = true;
        self.alt = AlternateScreen::new(self.cols, self.rows);
        self.cursor_col = 0;
        self.cursor_row = 0;
        self.saved_col = 0;
        self.saved_row = 0;
    }

    pub fn exit_alt(&mut self) {
        if !self.is_alt {
            return;
        }
        self.is_alt = false;
        self.cursor_col = self.saved_main_col;
        self.cursor_row = self.saved_main_row;
        self.alt = AlternateScreen::new(self.cols, self.rows);
        self.ensure_row();
    }

    pub fn set_scroll_region(&mut self, top: usize, bottom: usize) {
        let max = self.active_rows().saturating_sub(1);
        self.scroll_region_top = top.min(max);
        self.scroll_region_bottom = bottom.min(max);
        if self.scroll_region_top > self.scroll_region_bottom {
            self.scroll_region_top = 0;
            self.scroll_region_bottom = max;
        }
        if self.is_alt {
            self.alt
                .set_scroll_region(self.scroll_region_top, self.scroll_region_bottom);
        }
    }

    pub fn move_cursor_col(&mut self, col: usize) {
        self.cursor_col = col.min(self.cols.saturating_sub(1));
        if self.is_alt {
            self.alt.cursor_col = self.cursor_col;
        }
    }

    pub fn move_cursor_row(&mut self, row: usize) {
        if self.is_alt {
            self.alt.cursor_row = row.min(self.alt.rows.saturating_sub(1));
            self.cursor_row = self.alt.cursor_row;
        } else {
            self.cursor_row = row;
            self.ensure_row();
            self.cursor_row = self.cursor_row.min(self.scrollback.len().saturating_sub(1));
        }
    }

    pub fn move_cursor_up(&mut self, n: usize) {
        let n = n.max(1);
        self.cursor_row = self.cursor_row.saturating_sub(n);
        if self.is_alt {
            self.alt.cursor_row = self.cursor_row;
        }
    }

    pub fn move_cursor_down(&mut self, n: usize) {
        let n = n.max(1);
        if self.is_alt {
            self.alt.cursor_row = (self.alt.cursor_row + n).min(self.alt.rows.saturating_sub(1));
            self.cursor_row = self.alt.cursor_row;
        } else {
            self.cursor_row += n;
            self.ensure_row();
        }
    }

    pub fn move_cursor_forward(&mut self, n: usize) {
        let n = n.max(1);
        let new = (self.cursor_col + n).min(self.cols.saturating_sub(1));
        self.cursor_col = new;
        if self.is_alt {
            self.alt.cursor_col = new;
        }
    }

    pub fn move_cursor_backward(&mut self, n: usize) {
        let n = n.max(1);
        self.cursor_col = self.cursor_col.saturating_sub(n);
        if self.is_alt {
            self.alt.cursor_col = self.cursor_col;
        }
    }

    /// Sets left and right margins for cursor movement (DECSLRM).
    pub fn set_margins(&mut self, left: usize, right: usize) {
        self.margin_left = left.min(self.cols.saturating_sub(1));
        self.margin_right = right.min(self.cols.saturating_sub(1));
        if self.margin_right <= self.margin_left {
            self.margin_left = 0;
            self.margin_right = self.cols.saturating_sub(1);
        }
        if self.is_alt {
            self.alt.margin_left = self.margin_left;
            self.alt.margin_right = self.margin_right;
            self.alt.use_margins = self.use_margins;
        }
    }

    pub fn alignment_test(&mut self) {
        if self.is_alt {
            self.alt.alignment_test();
        } else {
            let len = self.scrollback.len();
            for r in 0..len {
                unsafe {
                    self.scrollback.row_raw_mut(r).fill(Cell {
                        ch: 'E',
                        ..Cell::BLANK
                    });
                }
            }
        }
    }

    /// Moves cursor within margins. Returns the clamped position.
    pub fn clamp_to_margins(&self, col: usize) -> usize {
        if self.use_margins {
            col.clamp(self.margin_left, self.margin_right)
        } else {
            col.min(self.cols.saturating_sub(1))
        }
    }

    /// Resizes both screens. Main scrollback is reset (proper reflow is
    /// future work).
    pub fn resize(&mut self, new_cols: usize, new_rows: usize) {
        self.cols = new_cols;
        self.rows = new_rows;
        self.alt.resize(new_cols, new_rows);
        self.cursor_col = self.cursor_col.min(new_cols.saturating_sub(1));
        if self.cursor_row >= new_rows {
            self.cursor_row = new_rows.saturating_sub(1);
        }
        self.scroll_region_top = 0;
        self.scroll_region_bottom = new_rows.saturating_sub(1);
        self.margin_left = 0;
        self.margin_right = new_cols.saturating_sub(1);
        self.use_margins = false;
    }
}
