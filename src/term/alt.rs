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
    pub row_map: Box<[u16]>,
    /// High-water written column count per **physical** row. Cells at
    /// `col >= written[phys]` are guaranteed to be `Cell::BLANK`, so blanking a
    /// recycled row on scroll only touches the written prefix.
    written: Box<[u32]>,
    /// Per-logical-row dirty bitmask (rows `0..128`) consumed by
    /// `sync_alt_to_scrollback` so marking a scroll region dirty is a single
    /// register bitwise OR (zero `memset` calls).
    pub dirty_rows: u128,
    /// Fallback dirty flag for terminals taller than 128 rows.
    pub dirty_overflow: bool,
    pub line_types: Box<[u8]>,
    /// True once any row receives a non-`LINE_NORMAL` type (DECDHL/DECDWL),
    /// allowing `scroll_up`/`scroll_down` to skip rotating `line_types` in the
    /// 99.99% normal case.
    pub has_non_normal_line_type: bool,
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
            row_map: (0..rows)
                .map(|r| r as u16)
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            written: vec![0u32; rows].into_boxed_slice(),
            dirty_rows: if rows >= 128 {
                u128::MAX
            } else if rows == 0 {
                0
            } else {
                (1u128 << rows) - 1
            },
            dirty_overflow: rows > 128,
            line_types: vec![LINE_NORMAL; rows].into_boxed_slice(),
            has_non_normal_line_type: false,
            cols,
            rows,
            state,
            rect_buf: Vec::new(),
        }
    }

    #[inline]
    fn mark_dirty_row(&mut self, row: usize) {
        if row < 128 {
            self.dirty_rows |= 1u128 << row;
        } else {
            self.dirty_overflow = true;
        }
    }

    #[inline]
    fn mark_dirty_range(&mut self, top: usize, bottom: usize) {
        if top < 128 {
            let hi = bottom.min(127);
            let count = hi - top + 1;
            let mask = if count >= 128 {
                u128::MAX
            } else {
                ((1u128 << count) - 1) << top
            };
            self.dirty_rows |= mask;
        }
        if bottom >= 128 {
            self.dirty_overflow = true;
        }
    }

    #[inline]
    pub fn index(&self, col: usize, row: usize) -> usize {
        self.row_map[row] as usize * self.cols + col
    }

    pub fn get(&self, col: usize, row: usize) -> &Cell {
        &self.cells[self.index(col, row)]
    }

    pub fn set(&mut self, col: usize, row: usize, cell: Cell) {
        let i = self.index(col, row);
        self.cells[i] = cell;
        let w = &mut self.written[self.row_map[row] as usize];
        *w = (*w).max(col as u32 + 1);
        self.mark_dirty_row(row);
    }

    /// Blanks row `row` with `ec`. When `ec` is `Cell::BLANK` only the
    /// previously written prefix is touched.
    #[inline]
    fn fill_row(&mut self, row: usize, ec: Cell) {
        let phys = self.row_map[row] as usize;
        let start = phys * self.cols;
        if ec == Cell::BLANK {
            let hi = (self.written[phys] as usize).min(self.cols);
            if hi > 0 {
                self.cells[start..start + hi].fill(Cell::BLANK);
                self.written[phys] = 0;
                self.mark_dirty_row(row);
            }
        } else {
            self.cells[start..start + self.cols].fill(ec);
            self.written[phys] = self.cols as u32;
            self.mark_dirty_row(row);
        }
    }

    #[inline]
    fn mark_all_written(&mut self) {
        self.written.fill(self.cols as u32);
        if self.rows > 0 {
            self.mark_dirty_range(0, self.rows - 1);
        }
    }

    pub fn row(&self, row: usize) -> &[Cell] {
        let s = self.index(0, row);
        &self.cells[s..s + self.cols]
    }

    pub fn row_mut(&mut self, row: usize) -> &mut [Cell] {
        self.written[self.row_map[row] as usize] = self.cols as u32;
        self.mark_dirty_row(row);
        let s = self.index(0, row);
        &mut self.cells[s..s + self.cols]
    }

    /// Bulk-writes a contiguous slice of printable ASCII bytes (`0x20..=0x7e`)
    /// directly into `self.cells`, updating `written` and `dirty_rows` once
    /// per row instead of once per character.
    pub fn write_ascii_slice(&mut self, bytes: &[u8], fg: u32, bg: u32, flags: u16) {
        if bytes.is_empty() || self.cols == 0 {
            return;
        }
        let cols = self.cols;
        let auto_wrap = self.state.auto_wrap;
        let mut offset = 0usize;
        while offset < bytes.len() {
            if self.state.pending_wrap {
                if auto_wrap {
                    self.carriage_return();
                    self.newline();
                } else {
                    self.state.cursor_col = cols - 1;
                }
                self.state.pending_wrap = false;
            }
            let wc = self.state.cursor_col.min(cols - 1);
            let row = self.state.cursor_row;
            let avail = cols - wc;
            let count = (bytes.len() - offset).min(avail);
            let end_col = wc + count;
            let phys = self.row_map[row] as usize;
            let base = phys * cols;
            let ec = self.erase_cell();
            if wc > 0 && self.cells[base + wc].ch == WIDE_CONT {
                self.cells[base + wc - 1] = ec;
            }
            if end_col < cols && self.cells[base + end_col].ch == WIDE_CONT {
                self.cells[base + end_col] = ec;
            }
            for (dst, &b) in self.cells[base + wc..base + end_col]
                .iter_mut()
                .zip(&bytes[offset..offset + count])
            {
                *dst = Cell {
                    ch: b as char,
                    fg,
                    bg,
                    flags,
                    extra_index: 0,
                };
            }
            let w = &mut self.written[phys];
            if (end_col as u32) > *w {
                *w = end_col as u32;
            }
            self.mark_dirty_row(row);
            offset += count;
            self.state.cursor_col = end_col;
            if self.state.cursor_col >= cols {
                if auto_wrap {
                    self.state.pending_wrap = true;
                } else {
                    self.state.cursor_col = cols - 1;
                }
            }
        }
    }

    /// Bulk-writes a UTF-8 string directly into `self.cells` using the O(1)
    /// `char_width_class` LUT. Stops before any zero-width / combining /
    /// extender character so the caller can handle it via `attach_extender`.
    /// Returns the number of leading bytes consumed.
    pub fn write_str_fast(&mut self, s: &str, fg: u32, bg: u32, flags: u16) -> usize {
        if s.is_empty() || self.cols == 0 {
            return 0;
        }
        let cols = self.cols;
        // If the preceding cell has an `extra_index` (e.g. a trailing ZWJ from
        // the previous chunk), let the caller handle the first char via
        // `attach_extender` so Mode 2027 grapheme joining is preserved.
        if !self.state.pending_wrap && self.state.cursor_col > 0 {
            let prev_col = self.state.cursor_col - 1;
            if prev_col < cols {
                let phys = self.row_map[self.state.cursor_row] as usize;
                let base = phys * cols;
                let check_col = if self.cells[base + prev_col].ch == WIDE_CONT && prev_col > 0 {
                    prev_col - 1
                } else {
                    prev_col
                };
                if self.cells[base + check_col].extra_index != 0 {
                    return 0;
                }
            }
        }
        let auto_wrap = self.state.auto_wrap;
        let bytes = s.as_bytes();
        let mut byte_pos = 0usize;
        let ec = self.erase_cell();

        while byte_pos < bytes.len() {
            if self.state.pending_wrap {
                if auto_wrap {
                    self.carriage_return();
                    self.newline();
                } else {
                    self.state.cursor_col = cols - 1;
                }
                self.state.pending_wrap = false;
            }
            let wc = self.state.cursor_col.min(cols - 1);
            let row = self.state.cursor_row;
            let phys = self.row_map[row] as usize;
            let base = phys * cols;
            let row_slice = &mut self.cells[base..base + cols];

            let mut col = wc;
            let mut stop_at_extender = false;
            let mut need_wrap_for_wide = false;
            let start_byte = byte_pos;

            for (rel, ch) in s[byte_pos..].char_indices() {
                let cls = scrollback::char_width_class(ch);
                if cls == 0 || cls == 3 {
                    stop_at_extender = true;
                    break;
                }
                let w = cls as usize;
                if w == 2 && col + 1 >= cols {
                    if auto_wrap {
                        need_wrap_for_wide = true;
                        break;
                    }
                    // No auto-wrap: cannot fit 2-cell char in last col; overwrite last col.
                    row_slice[cols - 1] = Cell {
                        ch,
                        fg,
                        bg,
                        flags,
                        extra_index: 0,
                    };
                    byte_pos = start_byte + rel + ch.len_utf8();
                    col = cols;
                    break;
                }
                let cell = Cell {
                    ch,
                    fg,
                    bg,
                    flags,
                    extra_index: 0,
                };
                if col == wc && wc > 0 && row_slice[wc].ch == WIDE_CONT {
                    row_slice[wc - 1] = ec;
                }
                row_slice[col] = cell;
                if w == 2 {
                    row_slice[col + 1] = Cell {
                        ch: WIDE_CONT,
                        ..cell
                    };
                }
                // A wide char we overwrote leaves its continuation orphaned.
                if col + w < cols && row_slice[col + w].ch == WIDE_CONT {
                    row_slice[col + w] = ec;
                }
                col += w;
                byte_pos = start_byte + rel + ch.len_utf8();
                if col >= cols {
                    break;
                }
            }

            if col > wc {
                let hi = &mut self.written[phys];
                if (col as u32) > *hi {
                    *hi = col as u32;
                }
                self.mark_dirty_row(row);
            }

            if need_wrap_for_wide {
                self.carriage_return();
                self.newline();
                self.state.pending_wrap = false;
                continue;
            }

            self.state.cursor_col = col;
            if self.state.cursor_col >= cols {
                if auto_wrap {
                    self.state.pending_wrap = true;
                } else {
                    self.state.cursor_col = cols - 1;
                }
            }

            if stop_at_extender {
                break;
            }
        }
        byte_pos
    }

    /// Blanks halves of wide characters that would be orphaned by writing a
    /// `w`-cell glyph at `col` on the cursor row.
    pub fn clear_wide_orphans(&mut self, col: usize, w: usize) {
        if col >= self.cols {
            return;
        }
        let row = self.state.cursor_row;
        let ec = self.erase_cell();
        if col > 0 && self.get(col, row).ch == WIDE_CONT {
            self.set(col - 1, row, ec);
        }
        let nxt = col + w;
        if nxt < self.cols && self.get(nxt, row).ch == WIDE_CONT {
            self.set(nxt, row, ec);
        }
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
        self.clear_wide_orphans(col, w);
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
        let max_col = self.cols.saturating_sub(1);
        self.state.cursor_col = self.state.cursor_col.min(max_col).saturating_sub(1);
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
        if self.cols == 0 {
            return;
        }
        let col = self.state.cursor_col.min(self.cols - 1);
        let end = (col + n).min(self.cols);
        let row = self.state.cursor_row;
        let ec = self.erase_cell();
        if col > 0 && self.get(col, row).ch == WIDE_CONT {
            self.set(col - 1, row, ec);
        }
        if end < self.cols && self.get(end, row).ch == WIDE_CONT {
            self.set(end, row, ec);
        }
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
            _ => self.fill_row(row, ec),
        }
    }

    pub fn erase_display(&mut self, mode: u16) {
        let ec = self.erase_cell();
        let row = self.state.cursor_row;
        match mode {
            0 => {
                self.erase_line(0);
                for r in (row + 1)..self.rows {
                    self.fill_row(r, ec);
                }
            },
            1 => {
                self.erase_line(1);
                for r in 0..row {
                    self.fill_row(r, ec);
                }
            },
            2 => {
                for r in 0..self.rows {
                    self.fill_row(r, ec);
                }
            },
            3 => {
                self.cells.fill(ec);
                self.mark_all_written();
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
        if top > bottom {
            return;
        }
        let region_len = bottom - top + 1;
        let count = n.min(region_len);
        if count == 0 {
            return;
        }
        if count < region_len {
            if count == 1 {
                let map = &mut self.row_map[top..=bottom];
                let last_idx = map.len() - 1;
                let first = map[0];
                let ptr = map.as_mut_ptr();
                for i in 0..last_idx {
                    // SAFETY: `i + 1 <= last_idx < map.len()`.
                    unsafe { *ptr.add(i) = *ptr.add(i + 1) };
                }
                map[last_idx] = first;
                if self.has_non_normal_line_type {
                    let lt = &mut self.line_types[top..=bottom];
                    let first_lt = lt[0];
                    lt.copy_within(1.., 0);
                    lt[last_idx] = first_lt;
                }
            } else {
                self.row_map[top..=bottom].rotate_left(count);
                if self.has_non_normal_line_type {
                    self.line_types[top..=bottom].rotate_left(count);
                }
            }
            self.mark_dirty_range(top, bottom);
        }
        let ec = self.erase_cell();
        for r in (bottom + 1 - count)..=bottom {
            self.fill_row(r, ec);
            if self.has_non_normal_line_type {
                self.line_types[r] = LINE_NORMAL;
            }
        }
    }

    pub fn scroll_down(&mut self, n: usize) {
        let top = self.state.scroll_region_top;
        let bottom = self
            .state
            .scroll_region_bottom
            .min(self.rows.saturating_sub(1));
        if top > bottom {
            return;
        }
        let region_len = bottom - top + 1;
        let count = n.min(region_len);
        if count == 0 {
            return;
        }
        if count < region_len {
            if count == 1 {
                let map = &mut self.row_map[top..=bottom];
                let last_idx = map.len() - 1;
                let last = map[last_idx];
                let ptr = map.as_mut_ptr();
                for i in (1..=last_idx).rev() {
                    // SAFETY: `i <= last_idx < map.len()` and `i >= 1`.
                    unsafe { *ptr.add(i) = *ptr.add(i - 1) };
                }
                map[0] = last;
                if self.has_non_normal_line_type {
                    let lt = &mut self.line_types[top..=bottom];
                    let last_lt = lt[last_idx];
                    lt.copy_within(..last_idx, 1);
                    lt[0] = last_lt;
                }
            } else {
                self.row_map[top..=bottom].rotate_right(count);
                if self.has_non_normal_line_type {
                    self.line_types[top..=bottom].rotate_right(count);
                }
            }
            self.mark_dirty_range(top, bottom);
        }
        let ec = self.erase_cell();
        for r in top..top + count {
            self.fill_row(r, ec);
            if self.has_non_normal_line_type {
                self.line_types[r] = LINE_NORMAL;
            }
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
        let region_len = bottom - cursor + 1;
        let count = n.min(region_len);
        if count == 0 {
            return;
        }
        if count < region_len {
            if count == 1 {
                let map = &mut self.row_map[cursor..=bottom];
                let last_idx = map.len() - 1;
                let last = map[last_idx];
                let ptr = map.as_mut_ptr();
                for i in (1..=last_idx).rev() {
                    // SAFETY: `i <= last_idx < map.len()` and `i >= 1`.
                    unsafe { *ptr.add(i) = *ptr.add(i - 1) };
                }
                map[0] = last;
                if self.has_non_normal_line_type {
                    let lt = &mut self.line_types[cursor..=bottom];
                    let last_lt = lt[last_idx];
                    lt.copy_within(..last_idx, 1);
                    lt[0] = last_lt;
                }
            } else {
                self.row_map[cursor..=bottom].rotate_right(count);
                if self.has_non_normal_line_type {
                    self.line_types[cursor..=bottom].rotate_right(count);
                }
            }
            self.mark_dirty_range(cursor, bottom);
        }
        let ec = self.erase_cell();
        for r in cursor..cursor + count {
            self.fill_row(r, ec);
            if self.has_non_normal_line_type {
                self.line_types[r] = LINE_NORMAL;
            }
        }
        self.state.cursor_col = 0;
        self.state.pending_wrap = false;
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
        let region_len = bottom - cursor + 1;
        let count = n.min(region_len);
        if count == 0 {
            return;
        }
        if count < region_len {
            if count == 1 {
                let map = &mut self.row_map[cursor..=bottom];
                let last_idx = map.len() - 1;
                let first = map[0];
                let ptr = map.as_mut_ptr();
                for i in 0..last_idx {
                    // SAFETY: `i + 1 <= last_idx < map.len()`.
                    unsafe { *ptr.add(i) = *ptr.add(i + 1) };
                }
                map[last_idx] = first;
                if self.has_non_normal_line_type {
                    let lt = &mut self.line_types[cursor..=bottom];
                    let first_lt = lt[0];
                    lt.copy_within(1.., 0);
                    lt[last_idx] = first_lt;
                }
            } else {
                self.row_map[cursor..=bottom].rotate_left(count);
                if self.has_non_normal_line_type {
                    self.line_types[cursor..=bottom].rotate_left(count);
                }
            }
            self.mark_dirty_range(cursor, bottom);
        }
        let ec = self.erase_cell();
        for r in (bottom + 1 - count)..=bottom {
            self.fill_row(r, ec);
            if self.has_non_normal_line_type {
                self.line_types[r] = LINE_NORMAL;
            }
        }
        self.state.cursor_col = 0;
        self.state.pending_wrap = false;
    }

    pub fn insert_chars(&mut self, n: usize) {
        if self.cols == 0 {
            return;
        }
        let col = self.state.cursor_col.min(self.cols - 1);
        let avail = self.cols.saturating_sub(col);
        let count = n.min(avail);
        if count == 0 {
            return;
        }
        let row = self.state.cursor_row;
        let ec = self.erase_cell();
        if col > 0 && self.get(col, row).ch == WIDE_CONT {
            self.set(col - 1, row, ec);
        }
        let shift = self.cols - col - count;
        if shift > 0 {
            let row_cells = self.row_mut(row);
            row_cells.copy_within(col..col + shift, col + count);
            // If a wide character was split at the right edge, blank its orphaned leading half.
            if let Some(last) = row_cells.last_mut()
                && crate::term::scrollback::char_col_width(last.ch) == 2
            {
                *last = ec;
            }
        }
        for c in col..col + count {
            self.set(c, row, ec);
        }
    }

    pub fn delete_chars(&mut self, n: usize) {
        if self.cols == 0 {
            return;
        }
        let col = self.state.cursor_col.min(self.cols - 1);
        let avail = self.cols.saturating_sub(col);
        let count = n.min(avail);
        if count == 0 {
            return;
        }
        let row = self.state.cursor_row;
        let ec = self.erase_cell();
        if col > 0 && self.get(col, row).ch == WIDE_CONT {
            self.set(col - 1, row, ec);
        }
        let shift = self.cols - col - count;
        if shift > 0 {
            let row_cells = self.row_mut(row);
            // If deletion ends mid-wide-char, blank the orphaned continuation before shifting.
            if row_cells[col + count].ch == WIDE_CONT {
                row_cells[col + count] = ec;
            }
            row_cells.copy_within(col + count..col + count + shift, col);
        }
        for c in (self.cols - count)..self.cols {
            self.set(c, row, ec);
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
            let src_start = self.row_map[r] as usize * old_cols;
            let dst_start = r * cols;
            cells[dst_start..dst_start + copy_cols]
                .copy_from_slice(&self.cells[src_start..src_start + copy_cols]);
            // If shrinking horizontally split a 2-cell wide character at the
            // right margin, blank the orphaned lead cell so it doesn't bleed.
            if cols < old_cols && copy_cols > 0 && self.cells[src_start + copy_cols].ch == WIDE_CONT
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
        self.written = vec![cols as u32; rows].into_boxed_slice();
        self.dirty_rows = if rows >= 128 {
            u128::MAX
        } else if rows == 0 {
            0
        } else {
            (1u128 << rows) - 1
        };
        self.dirty_overflow = rows > 128;
        self.row_map = (0..rows)
            .map(|r| r as u16)
            .collect::<Vec<_>>()
            .into_boxed_slice();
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
        self.mark_all_written();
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

        for row in dt..dt + actual_height {
            let idx = (row - dt) * actual_width;
            let dst_start = self.index(dl, row);
            self.written[self.row_map[row] as usize] = self.cols as u32;
            self.mark_dirty_row(row);
            self.cells[dst_start..dst_start + actual_width]
                .copy_from_slice(&self.rect_buf[idx..idx + actual_width]);
        }
    }
}
