use crate::term::{
    scrollback::{self, Cell, LINE_NORMAL, WIDE_CONT},
    vte::state::GridState,
};

/// A fixed-size grid used for the alternate screen (smcup / rmcup).
///
/// No scrollback history — only `rows` visible rows.  This lives on the
/// worker thread exclusively so no synchronisation is required.
pub struct AlternateScreen {
    pub cells: Box<[Cell]>,
    pub line_types: Box<[u8]>,
    pub cols: usize,
    pub rows: usize,
    pub state: GridState,
    pub rect_buf: Vec<Cell>,
}

impl AlternateScreen {
    pub fn erase_cell(&self) -> Cell {
        Cell {
            ch: ' ',
            fg: 0,
            bg: self.state.erase_bg,
            flags: 0,
            extra_index: 0,
        }
    }
    pub fn new(cols: usize, rows: usize) -> Self {
        let mut state = GridState::new(cols);
        state.scroll_region_bottom = rows.saturating_sub(1);
        state.margin_right = cols.saturating_sub(1);
        Self {
            cells: vec![Cell::BLANK; cols * rows].into_boxed_slice(),
            line_types: vec![LINE_NORMAL; rows].into_boxed_slice(),
            cols,
            rows,
            state,
            rect_buf: Vec::new(),
        }
    }

    pub fn index(&self, col: usize, row: usize) -> usize {
        row * self.cols + col
    }

    pub fn get(&self, col: usize, row: usize) -> &Cell {
        &self.cells[self.index(col, row)]
    }

    pub fn set(&mut self, col: usize, row: usize, cell: Cell) {
        let i = self.index(col, row);
        self.cells[i] = cell;
    }

    pub fn row(&self, row: usize) -> &[Cell] {
        let s = self.index(0, row);
        &self.cells[s..s + self.cols]
    }

    pub fn row_mut(&mut self, row: usize) -> &mut [Cell] {
        let s = self.index(0, row);
        &mut self.cells[s..s + self.cols]
    }

    pub fn advance_cursor(&mut self, cell: Cell) {
        let col = self.state.cursor_col;
        if col >= self.cols {
            if self.state.auto_wrap {
                self.state.pending_wrap = true;
            }
            return;
        }
        let w = scrollback::char_col_width(cell.ch);
        self.set(col, self.state.cursor_row, cell);
        if w == 2 && col + 1 < self.cols {
            self.set(
                col + 1,
                self.state.cursor_row,
                Cell {
                    ch: WIDE_CONT,
                    ..cell
                },
            );
        }
        self.state.cursor_col = (col + w).min(self.cols);
        if self.state.cursor_col >= self.cols {
            if self.state.auto_wrap {
                self.state.pending_wrap = true;
            } else {
                self.state.cursor_col = self.cols.saturating_sub(1);
            }
        }
    }

    pub fn backspace(&mut self) {
        self.state.cursor_col = self.state.cursor_col.saturating_sub(1);
        self.state.pending_wrap = false;
    }

    pub fn tab_next(&mut self) {
        let col = self.state.cursor_col + 1;
        if col >= self.state.tab_stops_len {
            self.state.cursor_col = self.cols.saturating_sub(1);
            return;
        }
        let word_idx = col >> 6;
        let bit_start = col & 63;
        let word = self.state.tab_stops[word_idx] & (!0u64 << bit_start);
        if word != 0 {
            self.state.cursor_col = (word_idx << 6) | word.trailing_zeros() as usize;
            return;
        }
        for (&w, wi) in self.state.tab_stops[word_idx + 1..]
            .iter()
            .zip(word_idx + 1..)
        {
            if w != 0 {
                self.state.cursor_col = (wi << 6) | w.trailing_zeros() as usize;
                return;
            }
        }
        self.state.cursor_col = self.cols.saturating_sub(1);
    }

    pub fn tab_clear(&mut self, mode: u16) {
        match mode {
            0 => {
                let col = self.state.cursor_col;
                if col < self.state.tab_stops_len {
                    self.state.tab_stops[col >> 6] &= !(1 << (col & 63));
                }
            },
            3 => {
                for w in self.state.tab_stops.iter_mut() {
                    *w = 0;
                }
            },
            _ => {},
        }
    }

    pub fn tab_set(&mut self) {
        let col = self.state.cursor_col;
        if col < self.state.tab_stops_len {
            self.state.tab_stops[col >> 6] |= 1 << (col & 63);
        }
    }

    pub fn tab_prev(&mut self) {
        if self.state.cursor_col == 0 {
            return;
        }
        let col = (self.state.cursor_col - 1).min(self.state.tab_stops_len.saturating_sub(1));
        let word_idx = col >> 6;
        let bit_start = col & 63;
        let mask = if bit_start == 63 {
            u64::MAX
        } else {
            (1u64 << (bit_start + 1)) - 1
        };
        let word = self.state.tab_stops[word_idx] & mask;
        if word != 0 {
            self.state.cursor_col = (word_idx << 6) | (63 - word.leading_zeros() as usize);
            return;
        }
        for i in (0..word_idx).rev() {
            let w = self.state.tab_stops[i];
            if w != 0 {
                self.state.cursor_col = (i << 6) | (63 - w.leading_zeros() as usize);
                return;
            }
        }
        self.state.cursor_col = 0;
    }

    pub fn newline(&mut self) {
        self.state.pending_wrap = false;
        let bottom = self
            .state
            .scroll_region_bottom
            .min(self.rows.saturating_sub(1));
        if self.state.cursor_row >= bottom {
            self.scroll_up(1);
        } else {
            self.state.cursor_row += 1;
        }
    }

    pub fn carriage_return(&mut self) {
        self.state.cursor_col = 0;
    }

    pub fn move_cursor_col(&mut self, col: usize) {
        self.state.cursor_col = col.min(self.cols.saturating_sub(1));
    }

    pub fn erase_chars(&mut self, n: usize) {
        let col = self.state.cursor_col;
        let end = (col + n).min(self.cols);
        let row = self.state.cursor_row;
        let ec = self.erase_cell();
        for c in col..end {
            self.set(c, row, ec);
        }
    }

    pub fn erase_line(&mut self, mode: u16) {
        if self.cols == 0 {
            return;
        }
        let col = self.state.cursor_col.min(self.cols - 1);
        let row = self.state.cursor_row;
        let ec = self.erase_cell();
        match mode {
            0 => {
                if col > 0 && self.get(col, row).ch == crate::term::scrollback::WIDE_CONT {
                    self.set(col - 1, row, ec);
                }
                for c in col..self.cols {
                    self.set(c, row, ec);
                }
            },
            1 => {
                if col + 1 < self.cols
                    && self.get(col + 1, row).ch == crate::term::scrollback::WIDE_CONT
                {
                    self.set(col + 1, row, ec);
                }
                for c in 0..=col {
                    self.set(c, row, ec);
                }
            },
            _ => self.row_mut(row).fill(ec),
        }
    }

    pub fn erase_display(&mut self, mode: u16) {
        let ec = self.erase_cell();
        let row = self.state.cursor_row;
        match mode {
            0 => {
                self.erase_line(0);
                for r in (row + 1)..self.rows {
                    self.row_mut(r).fill(ec);
                }
            },
            1 => {
                self.erase_line(1);
                for r in 0..row {
                    self.row_mut(r).fill(ec);
                }
            },
            2 => {
                for r in 0..self.rows {
                    self.row_mut(r).fill(ec);
                }
            },
            3 => {
                self.cells.fill(ec);
            },
            _ => {},
        }
    }

    pub fn scroll_up(&mut self, n: usize) {
        let top = self.state.scroll_region_top;
        let bottom = self
            .state
            .scroll_region_bottom
            .min(self.rows.saturating_sub(1));
        let count = n.min(bottom.saturating_sub(top).wrapping_add(1));
        if count == 0 {
            return;
        }
        let width = self.cols;
        if bottom + 1 > top + count {
            self.cells
                .copy_within((top + count) * width..(bottom + 1) * width, top * width);
        }
        let ec = self.erase_cell();
        for r in (bottom + 1).saturating_sub(count)..=bottom {
            self.row_mut(r).fill(ec);
        }
    }

    pub fn scroll_down(&mut self, n: usize) {
        let top = self.state.scroll_region_top;
        let bottom = self
            .state
            .scroll_region_bottom
            .min(self.rows.saturating_sub(1));
        let count = n.min(bottom.saturating_sub(top).wrapping_add(1));
        if count == 0 {
            return;
        }
        let width = self.cols;
        if bottom + 1 > top + count {
            self.cells.copy_within(
                top * width..(bottom + 1 - count) * width,
                (top + count) * width,
            );
        }
        let ec = self.erase_cell();
        for r in top..top + count {
            self.row_mut(r).fill(ec);
        }
    }

    pub fn insert_lines(&mut self, n: usize) {
        let top = self.state.scroll_region_top;
        let bottom = self
            .state
            .scroll_region_bottom
            .min(self.rows.saturating_sub(1));
        let cursor = self.state.cursor_row;
        if cursor < top || cursor > bottom {
            return;
        }
        let count = n.min(bottom.saturating_sub(cursor).wrapping_add(1));
        if count == 0 {
            return;
        }
        let width = self.cols;
        let shift_start = cursor;
        let shift_end = bottom + 1 - count;
        if shift_end > shift_start {
            self.cells.copy_within(
                shift_start * width..shift_end * width,
                (shift_start + count) * width,
            );
        }
        let ec = self.erase_cell();
        for r in 0..count {
            self.row_mut(shift_start + r).fill(ec);
        }
    }

    pub fn delete_lines(&mut self, n: usize) {
        let top = self.state.scroll_region_top;
        let bottom = self
            .state
            .scroll_region_bottom
            .min(self.rows.saturating_sub(1));
        let cursor = self.state.cursor_row;
        if cursor < top || cursor > bottom {
            return;
        }
        let count = n.min(bottom.saturating_sub(cursor).wrapping_add(1));
        if count == 0 {
            return;
        }
        let width = self.cols;
        let shift_start = cursor + count;
        if shift_start <= bottom {
            self.cells
                .copy_within(shift_start * width..(bottom + 1) * width, cursor * width);
        }
        let ec = self.erase_cell();
        for r in (bottom + 1).saturating_sub(count)..=bottom {
            self.row_mut(r).fill(ec);
        }
    }

    pub fn insert_chars(&mut self, n: usize) {
        let col = self.state.cursor_col;
        let avail = self.cols.saturating_sub(col);
        let count = n.min(avail);
        if count == 0 {
            return;
        }
        let shift = self.cols - col - count;
        if shift > 0 {
            let row = self.state.cursor_row;
            self.row_mut(row).copy_within(col..col + shift, col + count);
        }
        let ec = self.erase_cell();
        for c in col..col + count {
            self.set(c, self.state.cursor_row, ec);
        }
    }

    pub fn delete_chars(&mut self, n: usize) {
        let col = self.state.cursor_col;
        let avail = self.cols.saturating_sub(col);
        let count = n.min(avail);
        if count == 0 {
            return;
        }
        let shift = self.cols - col - count;
        if shift > 0 {
            let row = self.state.cursor_row;
            self.row_mut(row)
                .copy_within(col + count..col + count + shift, col);
        }
        let ec = self.erase_cell();
        for c in (self.cols - count)..self.cols {
            self.set(c, self.state.cursor_row, ec);
        }
    }

    pub fn set_scroll_region(&mut self, top: usize, bottom: usize) {
        self.state.scroll_region_top = top.min(self.rows.saturating_sub(1));
        self.state.scroll_region_bottom = bottom.min(self.rows.saturating_sub(1));
        if self.state.scroll_region_top > self.state.scroll_region_bottom {
            self.state.scroll_region_top = 0;
            self.state.scroll_region_bottom = self.rows.saturating_sub(1);
        }
    }

    pub fn save_cursor(&mut self) {
        self.state.saved_col = self.state.cursor_col;
        self.state.saved_row = self.state.cursor_row;
    }

    pub fn restore_cursor(&mut self) {
        self.state.cursor_col = self.state.saved_col.min(self.cols.saturating_sub(1));
        self.state.cursor_row = self.state.saved_row.min(self.rows.saturating_sub(1));
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let old_cols = self.cols;
        let old_rows = self.rows;
        if cols == old_cols && rows == old_rows {
            return;
        }

        let mut cells = vec![Cell::BLANK; cols * rows].into_boxed_slice();
        let copy_cols = old_cols.min(cols);
        let copy_rows = old_rows.min(rows);
        for r in 0..copy_rows {
            let src_start = r * old_cols;
            let dst_start = r * cols;
            cells[dst_start..dst_start + copy_cols]
                .copy_from_slice(&self.cells[src_start..src_start + copy_cols]);
            // If shrinking horizontally split a 2-cell wide character at the
            // right margin, blank the orphaned lead cell so it doesn't bleed.
            if cols < old_cols
                && copy_cols > 0
                && self.cells[src_start + copy_cols].ch == WIDE_CONT
            {
                cells[dst_start + copy_cols - 1] = Cell::BLANK;
            }
        }

        let mut line_types = vec![LINE_NORMAL; rows].into_boxed_slice();
        for (dst, src) in line_types
            .iter_mut()
            .zip(self.line_types.iter().take(copy_rows))
        {
            *dst = *src;
        }

        self.cells = cells;
        self.line_types = line_types;
        self.cols = cols;
        self.rows = rows;
        self.state.cursor_col = self.state.cursor_col.min(cols.saturating_sub(1));
        self.state.cursor_row = self.state.cursor_row.min(rows.saturating_sub(1));
        self.state.saved_col = self.state.saved_col.min(cols.saturating_sub(1));
        self.state.saved_row = self.state.saved_row.min(rows.saturating_sub(1));
        self.state.scroll_region_top = 0;
        self.state.scroll_region_bottom = rows.saturating_sub(1);
        self.state.margin_left = 0;
        self.state.margin_right = cols.saturating_sub(1);
        self.state.use_margins = false;
        self.state.protect_mode = false;
        self.state.resize_tab_stops(old_cols, cols);
    }

    pub fn alignment_test(&mut self) {
        let ec = self.erase_cell();
        self.cells.fill(Cell { ch: 'E', ..ec });
    }

    pub fn rect_fill(&mut self, ch: char, top: usize, left: usize, bottom: usize, right: usize) {
        let t = top.min(self.rows.saturating_sub(1));
        let b = bottom.min(self.rows.saturating_sub(1));
        let l = left.min(self.cols.saturating_sub(1));
        let r = right.min(self.cols.saturating_sub(1));
        if t > b || l > r {
            return;
        }
        let ec = self.erase_cell();
        for row in t..=b {
            let row_slice = self.row_mut(row);
            for cell in &mut row_slice[l..=r] {
                *cell = Cell { ch, ..ec };
            }
        }
    }

    pub fn rect_copy(
        &mut self,
        src_t: usize,
        src_l: usize,
        src_b: usize,
        src_r: usize,
        dst_t: usize,
        dst_l: usize,
    ) {
        let st = src_t.min(self.rows.saturating_sub(1));
        let sb = src_b.min(self.rows.saturating_sub(1));
        let sl = src_l.min(self.cols.saturating_sub(1));
        let sr = src_r.min(self.cols.saturating_sub(1));
        if st > sb || sl > sr {
            return;
        }
        let height = sb - st + 1;
        let width = sr - sl + 1;

        let dt = dst_t;
        let dl = dst_l;
        if dt >= self.rows || dl >= self.cols {
            return;
        }
        let max_dt = (dt + height - 1).min(self.rows.saturating_sub(1));
        let max_dl = (dl + width - 1).min(self.cols.saturating_sub(1));

        let actual_height = max_dt - dt + 1;
        let actual_width = max_dl - dl + 1;

        self.rect_buf.clear();
        self.rect_buf.reserve(actual_width * actual_height);
        for row in st..st + actual_height {
            let start = self.index(sl, row);
            self.rect_buf
                .extend_from_slice(&self.cells[start..start + actual_width]);
        }

        let cols = self.cols;
        for row in dt..dt + actual_height {
            let idx = (row - dt) * actual_width;
            let dst_start = row * cols + dl;
            self.cells[dst_start..dst_start + actual_width]
                .copy_from_slice(&self.rect_buf[idx..idx + actual_width]);
        }
    }
}
