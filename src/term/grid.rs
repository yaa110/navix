use std::sync::Arc;

use crate::term::{
    AlternateScreen,
    cell::{Cell, CellExtra, WIDE_CONT},
    scrollback::{LINE_NORMAL, ScrollbackBuffer},
};

/// Manages the terminal's data model: main scrollback, alternate screen,
/// cursor state, scroll regions, and viewport.
pub struct TerminalGrid {
    pub alt: AlternateScreen,
    pub auto_wrap: bool,
    pub cell_height: f32,
    pub cell_width: f32,
    pub cols: usize,
    pub cursor_col: usize,
    pub cursor_row: usize,
    pub erase_bg: u32,
    pub extra_table: Vec<CellExtra>,
    pub insert_mode: bool,
    pub is_alt: bool,
    pub margin_left: usize,
    pub margin_right: usize,
    pub pending_wrap: bool,
    pub rect_buf: Vec<Cell>,
    pub rows: usize,
    pub saved_col: usize,
    pub saved_row: usize,
    pub scroll_region_bottom: usize,
    pub scroll_region_top: usize,
    pub scrollback: Arc<ScrollbackBuffer>,
    pub sync_output: bool,
    pub use_margins: bool,
    pub viewport_top: usize,
    saved_main_col: usize,
    saved_main_row: usize,
}

impl TerminalGrid {
    pub fn new(
        cols: usize,
        rows: usize,
        cell_width: f32,
        cell_height: f32,
        scrollback_capacity: usize,
    ) -> Self {
        Self {
            alt: AlternateScreen::new(cols, rows),
            auto_wrap: true,
            cell_height,
            cell_width,
            cols,
            cursor_col: 0,
            cursor_row: 0,
            erase_bg: 0,
            extra_table: Vec::new(),
            insert_mode: false,
            is_alt: false,
            margin_left: 0,
            margin_right: cols.saturating_sub(1),
            pending_wrap: false,
            rect_buf: Vec::new(),
            rows,
            saved_col: 0,
            saved_row: 0,
            scroll_region_bottom: rows.saturating_sub(1),
            scroll_region_top: 0,
            scrollback: Arc::new(ScrollbackBuffer::new(cols, scrollback_capacity)),
            sync_output: false,
            use_margins: false,
            viewport_top: 0,
            saved_main_col: 0,
            saved_main_row: 0,
        }
    }

    /// Returns a blank cell filled with the currently active erase background
    /// color (BCE — Background Color Erase per VT220+).
    pub fn erase_cell(&self) -> Cell {
        if self.is_alt {
            self.alt.erase_cell()
        } else {
            Cell {
                ch: ' ',
                fg: 0,
                bg: self.erase_bg,
                flags: 0,
                extra_index: 0,
            }
        }
    }

    /// Sets the erase background color on the active screen.
    pub fn set_erase_bg(&mut self, bg: u32) {
        if self.is_alt {
            self.alt.state.erase_bg = bg;
        } else {
            self.erase_bg = bg;
        }
    }

    /// Returns the currently active erase background color.
    pub fn active_erase_bg(&self) -> u32 {
        if self.is_alt {
            self.alt.state.erase_bg
        } else {
            self.erase_bg
        }
    }

    /// Returns the number of rows in the currently active screen.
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
        if self.cursor_col >= self.cols {
            self.cursor_col = self.cols.saturating_sub(1);
        }
        if self.scrollback.len() == 0 {
            let ec = self.erase_cell();
            self.scrollback.push_blank(ec);
            self.cursor_row = 0;
            return;
        }
        let needed = self
            .cursor_row
            .saturating_sub(self.scrollback.len().saturating_sub(1));
        if needed > 0 {
            let ec = self.erase_cell();
            self.scrollback.push_blanks(needed, ec);
        }
    }

    /// Marks a logical row as dirty for the renderer by converting to physical row.
    #[inline]
    fn mark_row_dirty(&self, logical: usize) {
        if let Some(phys) = self.scrollback.logical_to_phys(logical) {
            self.scrollback.mark_row_dirty(phys);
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
    pub fn place_cell(&mut self, cell: Cell, w: usize, ul: u32, hyperlink_id: u32) {
        self.ensure_row();
        if self.is_alt {
            if self.alt.state.pending_wrap {
                if self.alt.state.auto_wrap {
                    self.alt.carriage_return();
                    self.alt.newline();
                } else {
                    self.alt.state.cursor_col = self.alt.cols.saturating_sub(1);
                }
                self.alt.state.pending_wrap = false;
            }
            if self.alt.state.insert_mode {
                self.alt.insert_chars(w);
            }
            let c = self.alt.state.cursor_col;
            if w == 2 && c + 1 >= self.alt.cols && self.alt.state.auto_wrap {
                self.alt.carriage_return();
                self.alt.newline();
                self.alt.state.pending_wrap = false;
            }
            self.alt.advance_cursor(cell);
            if (ul != 0 || hyperlink_id != 0) && c < self.alt.cols {
                let placed = &mut self.alt.cells[self.alt.index(c, self.alt.state.cursor_row)];
                let extra = Cell::extra_mut(&mut self.extra_table, placed);
                extra.underline_color = ul;
                extra.hyperlink_id = hyperlink_id;
            }
            if self.alt.state.cursor_col >= self.alt.cols {
                if self.alt.state.auto_wrap {
                    self.alt.state.pending_wrap = true;
                } else {
                    self.alt.state.cursor_col = self.alt.cols.saturating_sub(1);
                }
            }
            self.cursor_col = self.alt.state.cursor_col;
            self.cursor_row = self.alt.state.cursor_row;
        } else {
            if self.pending_wrap {
                if self.auto_wrap {
                    let ec = self.erase_cell();
                    self.cursor_row = self.scrollback.push_blank_wrapped(ec);
                    self.cursor_col = 0;
                } else {
                    self.cursor_col = self.cols.saturating_sub(1);
                }
                self.pending_wrap = false;
            }
            if self.insert_mode {
                self.insert_chars(w);
            }
            let c = self.cursor_col;
            if self.auto_wrap && w == 2 && c + 1 >= self.cols {
                let ec = self.erase_cell();
                self.cursor_row = self.scrollback.push_blank_wrapped(ec);
                self.cursor_col = 0;
                self.pending_wrap = false;
            }
            let wc = self.cursor_col.min(self.cols.saturating_sub(1));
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
                if ul != 0 || hyperlink_id != 0 {
                    let extra = Cell::extra_mut(&mut self.extra_table, &mut row[wc]);
                    extra.underline_color = ul;
                    extra.hyperlink_id = hyperlink_id;
                }
            }
            self.mark_row_dirty(wr);
            self.cursor_col = wc + w;
            if self.cursor_col >= self.cols {
                if self.auto_wrap {
                    self.pending_wrap = true;
                } else {
                    self.cursor_col = self.cols.saturating_sub(1);
                }
            }
        }
    }

    /// Writes a single ASCII character directly at cursor.
    /// The hot path for `print_bulk`. No width check (always 1), no
    /// function-call overhead per char.
    pub fn write_ascii(
        &mut self,
        ch: char,
        fg: u32,
        bg: u32,
        flags: u16,
        ul: u32,
        hyperlink_id: u32,
    ) {
        debug_assert!(ch as u32 <= 0x7f);
        self.ensure_row();
        if self.is_alt {
            if self.alt.state.pending_wrap {
                if self.alt.state.auto_wrap {
                    self.alt.carriage_return();
                    self.alt.newline();
                } else {
                    self.alt.state.cursor_col = self.alt.cols.saturating_sub(1);
                }
                self.alt.state.pending_wrap = false;
            }
            if self.alt.state.insert_mode {
                self.alt.insert_chars(1);
            }
            self.alt.set(
                self.alt.state.cursor_col,
                self.alt.state.cursor_row,
                Cell {
                    ch,
                    fg,
                    bg,
                    flags,
                    extra_index: 0,
                },
            );
            if ul != 0 || hyperlink_id != 0 {
                let col = self.alt.state.cursor_col;
                let row = self.alt.state.cursor_row;
                let placed = &mut self.alt.cells[self.alt.index(col, row)];
                let extra = Cell::extra_mut(&mut self.extra_table, placed);
                extra.underline_color = ul;
                extra.hyperlink_id = hyperlink_id;
            }
            self.alt.state.cursor_col += 1;
            if self.alt.state.cursor_col >= self.alt.cols {
                if self.alt.state.auto_wrap {
                    self.alt.state.pending_wrap = true;
                } else {
                    self.alt.state.cursor_col = self.alt.cols.saturating_sub(1);
                }
            }
            self.cursor_col = self.alt.state.cursor_col;
            self.cursor_row = self.alt.state.cursor_row;
        } else {
            if self.pending_wrap {
                if self.auto_wrap {
                    let ec = self.erase_cell();
                    self.cursor_row = self.scrollback.push_blank_wrapped(ec);
                    self.cursor_col = 0;
                } else {
                    self.cursor_col = self.cols.saturating_sub(1);
                }
                self.pending_wrap = false;
            }
            if self.insert_mode {
                self.insert_chars(1);
            }
            let wc = self.cursor_col.min(self.cols.saturating_sub(1));
            let wr = self.cursor_row;
            unsafe {
                let row = self.scrollback.row_raw_mut(wr);
                *row.get_unchecked_mut(wc) = Cell {
                    ch,
                    fg,
                    bg,
                    flags,
                    extra_index: 0,
                };
                if ul != 0 || hyperlink_id != 0 {
                    let extra = Cell::extra_mut(&mut self.extra_table, &mut row[wc]);
                    extra.underline_color = ul;
                    extra.hyperlink_id = hyperlink_id;
                }
            }
            self.mark_row_dirty(wr);
            self.cursor_col = wc + 1;
            if self.cursor_col >= self.cols {
                if self.auto_wrap {
                    self.pending_wrap = true;
                } else {
                    self.cursor_col = self.cols.saturating_sub(1);
                }
            }
        }
    }

    /// Bulk-write `n` blank rows. Single atomic metadata update at the end.
    pub fn push_blanks(&mut self, n: usize) {
        let ec = self.erase_cell();
        self.scrollback.push_blanks(n, ec);
    }

    pub fn newline(&mut self) {
        self.pending_wrap = false;
        if self.is_alt {
            self.alt.newline();
            self.cursor_col = self.alt.state.cursor_col;
            self.cursor_row = self.alt.state.cursor_row;
        } else {
            self.cursor_col = 0;
            self.cursor_row += 1;
        }
    }

    pub fn carriage_return(&mut self) {
        self.cursor_col = 0;
        self.pending_wrap = false;
        if self.is_alt {
            self.alt.state.cursor_col = 0;
            self.alt.state.pending_wrap = false;
        }
    }

    pub fn backspace(&mut self) {
        self.cursor_col = self.cursor_col.saturating_sub(1);
        self.pending_wrap = false;
        if self.is_alt {
            self.alt.state.cursor_col = self.cursor_col;
            self.alt.state.pending_wrap = false;
        }
    }

    pub fn tab_next(&mut self) {
        if self.is_alt {
            self.alt.tab_next();
            self.cursor_col = self.alt.state.cursor_col;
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
            self.cursor_col = self.alt.state.cursor_col;
        } else {
            if self.cursor_col == 0 {
                return;
            }
            let mut col = self.cursor_col;
            loop {
                col -= 1;
                if col == 0 || col.is_multiple_of(8) {
                    self.cursor_col = col;
                    return;
                }
            }
        }
    }

    /// Sets the line type for the current cursor row.
    /// Used by ESC #3/#4/#5/#6 sequences.
    pub fn set_line_type(&mut self, line_type: u8) {
        if self.is_alt {
            if self.cursor_row < self.alt.line_types.len() {
                self.alt.line_types[self.cursor_row] = line_type;
            }
        } else {
            self.scrollback.set_line_type(self.cursor_row, line_type);
        }
    }

    /// Returns the line type for a given row.
    ///
    /// TODO: The renderer should call this for each visible row to determine:
    /// - Character cell width (double for LINE_DWL, normal for others)
    /// - Vertical clipping (top/bottom half for LINE_DHL_TOP/DHL_BOTTOM)
    /// - Row height allocation (2× for DHL pairs)
    pub fn get_line_type(&self, row: usize) -> u8 {
        if self.is_alt {
            if row < self.alt.line_types.len() {
                self.alt.line_types[row]
            } else {
                LINE_NORMAL
            }
        } else {
            let sb_len = self.scrollback.len();
            if row < sb_len {
                self.scrollback.line_type(row)
            } else {
                LINE_NORMAL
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
        let col = self.cursor_col.min(self.cols.saturating_sub(1));
        let end = (col + n).min(self.cols);
        let ec = self.erase_cell();
        let row = unsafe { self.scrollback.row_raw_mut(row_idx) };
        row[col..end].fill(ec);
        self.mark_row_dirty(row_idx);
    }

    pub fn erase_line(&mut self, mode: u16) {
        if self.is_alt {
            self.alt.erase_line(mode);
            return;
        }
        self.ensure_row();
        let row_idx = self.cursor_row;
        let col = self.cursor_col.min(self.cols.saturating_sub(1));
        let ec = self.erase_cell();
        let row = unsafe { self.scrollback.row_raw_mut(row_idx) };
        match mode {
            0 => row[col..].fill(ec),
            1 => row[..=col.min(self.cols - 1)].fill(ec),
            _ => row.fill(ec),
        }
        self.mark_row_dirty(row_idx);
    }

    pub fn erase_display(&mut self, mode: u16) {
        if self.is_alt {
            self.alt.erase_display(mode);
            return;
        }
        self.erase_line(mode);
        let len = self.scrollback.len();
        let cur_row = self.cursor_row;
        let ec = self.erase_cell();
        match mode {
            0 => {
                for r in (cur_row + 1)..len {
                    unsafe {
                        self.scrollback.row_raw_mut(r).fill(ec);
                    }
                    self.mark_row_dirty(r);
                }
            },
            1 => {
                for r in 0..cur_row {
                    unsafe {
                        self.scrollback.row_raw_mut(r).fill(ec);
                    }
                    self.mark_row_dirty(r);
                }
            },
            2 => {
                for r in 0..len {
                    unsafe {
                        self.scrollback.row_raw_mut(r).fill(ec);
                    }
                    self.mark_row_dirty(r);
                }
            },
            3 => {
                self.scrollback.clear_history();
            },
            _ => {},
        }
    }

    pub fn scroll_up(&mut self, n: usize) {
        let count = n.max(1);
        if self.is_alt {
            self.alt.scroll_up(count);
            self.cursor_col = self.alt.state.cursor_col;
            self.cursor_row = self.alt.state.cursor_row;
            return;
        }
        let sb_len = self.scrollback.len();
        let viewport_start = sb_len.saturating_sub(self.rows);
        let region_bottom = (viewport_start
            + self.scroll_region_bottom.min(self.rows.saturating_sub(1)))
        .min(sb_len.saturating_sub(1));
        if self.cursor_row >= region_bottom {
            self.cursor_row = self.scrollback.len();
            let ec = self.erase_cell();
            self.scrollback.push_blanks(count, ec);
        } else {
            self.cursor_row = (self.cursor_row + count).min(region_bottom);
        }
    }

    pub fn scroll_down(&mut self, n: usize) {
        let count = n.max(1);
        if self.is_alt {
            self.alt.scroll_down(count);
            self.cursor_col = self.alt.state.cursor_col;
            self.cursor_row = self.alt.state.cursor_row;
            return;
        }
        self.cursor_row = self.cursor_row.saturating_sub(count);
    }

    pub fn insert_lines(&mut self, n: usize) {
        if self.is_alt {
            self.alt.insert_lines(n);
            self.cursor_col = 0;
            self.cursor_row = self.alt.state.cursor_row;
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
        let ec = self.erase_cell();
        self.scrollback.push_blanks(shift_count, ec);
        self.cursor_col = 0;
    }

    pub fn delete_lines(&mut self, n: usize) {
        if self.is_alt {
            self.alt.delete_lines(n);
            self.cursor_col = 0;
            self.cursor_row = self.alt.state.cursor_row;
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
        let ec = self.erase_cell();
        for r in self.cursor_row..end {
            unsafe {
                self.scrollback.row_raw_mut(r).fill(ec);
            }
            self.mark_row_dirty(r);
        }
        self.cursor_col = 0;
    }

    pub fn insert_chars(&mut self, n: usize) {
        if self.is_alt {
            self.alt.insert_chars(n);
            self.cursor_col = self.alt.state.cursor_col;
            return;
        }
        self.ensure_row();
        let col = self.cursor_col.min(self.cols.saturating_sub(1));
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
        let ec = self.erase_cell();
        row[col..col + count].fill(ec);
        self.mark_row_dirty(row_idx);
    }

    pub fn delete_chars(&mut self, n: usize) {
        if self.is_alt {
            self.alt.delete_chars(n);
            self.cursor_col = self.alt.state.cursor_col;
            return;
        }
        self.ensure_row();
        let col = self.cursor_col.min(self.cols.saturating_sub(1));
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
        let ec = self.erase_cell();
        row[self.cols - count..].fill(ec);
        self.mark_row_dirty(row_idx);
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
        self.pending_wrap = false;
        if self.is_alt {
            self.alt.state.cursor_col = self.cursor_col;
            self.alt.state.pending_wrap = false;
        }
    }

    pub fn move_cursor_row(&mut self, row: usize) {
        self.pending_wrap = false;
        if self.is_alt {
            self.alt.state.cursor_row = row.min(self.alt.rows.saturating_sub(1));
            self.cursor_row = self.alt.state.cursor_row;
        } else {
            self.cursor_row = row;
            self.ensure_row();
            self.cursor_row = self.cursor_row.min(self.scrollback.len().saturating_sub(1));
        }
    }

    pub fn move_cursor_up(&mut self, n: usize) {
        let n = n.max(1);
        if self.is_alt {
            let top = self.alt.state.scroll_region_top;
            self.alt.state.cursor_row = self.alt.state.cursor_row.saturating_sub(n).max(top);
            self.cursor_row = self.alt.state.cursor_row;
            self.alt.state.pending_wrap = false;
        } else {
            let top = self.scroll_region_top;
            self.cursor_row = self.cursor_row.saturating_sub(n).max(top);
        }
        self.pending_wrap = false;
    }

    pub fn move_cursor_down(&mut self, n: usize) {
        let n = n.max(1);
        self.pending_wrap = false;
        if self.is_alt {
            self.alt.state.pending_wrap = false;
            let bottom = self.alt.state.scroll_region_bottom;
            self.alt.state.cursor_row = (self.alt.state.cursor_row + n).min(bottom);
            self.cursor_row = self.alt.state.cursor_row;
        } else {
            let sb_len = self.scrollback.len();
            let viewport_start = sb_len.saturating_sub(self.rows);
            let bottom = (viewport_start + self.scroll_region_bottom).min(sb_len.saturating_sub(1));
            self.cursor_row = (self.cursor_row + n).min(bottom);
            self.ensure_row();
        }
    }

    pub fn move_cursor_forward(&mut self, n: usize) {
        let n = n.max(1);
        self.pending_wrap = false;
        let right = if self.use_margins {
            self.margin_right
        } else {
            self.cols.saturating_sub(1)
        };
        let new = (self.cursor_col + n).min(right);
        self.cursor_col = new;
        if self.is_alt {
            self.alt.state.cursor_col = new;
            self.alt.state.pending_wrap = false;
        }
    }

    pub fn move_cursor_backward(&mut self, n: usize) {
        let n = n.max(1);
        let left = if self.use_margins {
            self.margin_left
        } else {
            0
        };
        let right = if self.use_margins {
            self.margin_right
        } else {
            self.cols.saturating_sub(1)
        };
        self.cursor_col = self.cursor_col.saturating_sub(n).max(left).min(right);
        self.pending_wrap = false;
        if self.is_alt {
            self.alt.state.cursor_col = self.cursor_col;
            self.alt.state.pending_wrap = false;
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
            self.alt.state.margin_left = self.margin_left;
            self.alt.state.margin_right = self.margin_right;
            self.alt.state.use_margins = self.use_margins;
        }
    }

    pub fn alignment_test(&mut self) {
        if self.is_alt {
            self.alt.alignment_test();
        } else {
            let ec = self.erase_cell();
            let len = self.scrollback.len();
            for r in 0..len {
                unsafe {
                    self.scrollback.row_raw_mut(r).fill(Cell { ch: 'E', ..ec });
                }
                self.mark_row_dirty(r);
            }
        }
    }

    pub fn rect_fill(&mut self, ch: char, top: usize, left: usize, bottom: usize, right: usize) {
        if self.is_alt {
            self.alt.rect_fill(ch, top, left, bottom, right);
            return;
        }
        let t = top.min(self.rows.saturating_sub(1));
        let b = bottom.min(self.rows.saturating_sub(1));
        let l = left.min(self.cols.saturating_sub(1));
        let r = right.min(self.cols.saturating_sub(1));
        if t > b || l > r {
            return;
        }
        let sb_len = self.scrollback.len();
        let viewport_start = sb_len.saturating_sub(self.rows);

        let start_row = (viewport_start + t).min(sb_len.saturating_sub(1));
        let end_row = (viewport_start + b).min(sb_len.saturating_sub(1));

        let ec = self.erase_cell();
        for row_idx in start_row..=end_row {
            let row = unsafe { self.scrollback.row_raw_mut(row_idx) };
            for cell in &mut row[l..=r] {
                *cell = Cell { ch, ..ec };
            }
            self.mark_row_dirty(row_idx);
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
        if self.is_alt {
            self.alt.rect_copy(src_t, src_l, src_b, src_r, dst_t, dst_l);
            return;
        }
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

        let sb_len = self.scrollback.len();
        let viewport_start = sb_len.saturating_sub(self.rows);

        self.rect_buf.clear();
        self.rect_buf.reserve(actual_width * actual_height);
        let rect_buf_ptr: *mut Vec<Cell> = &mut self.rect_buf;

        for row_offset in 0..actual_height {
            let row_idx = (viewport_start + st + row_offset).min(sb_len.saturating_sub(1));
            unsafe {
                let row_slice = self.scrollback.row_raw(row_idx);
                (*rect_buf_ptr).extend_from_slice(&row_slice[sl..sl + actual_width]);
            }
        }

        let mut i = 0;
        for row_offset in 0..actual_height {
            let row_idx = (viewport_start + dt + row_offset).min(sb_len.saturating_sub(1));
            unsafe {
                let row_slice = self.scrollback.row_raw_mut(row_idx);
                let src_ptr = (*rect_buf_ptr).as_ptr();
                let src = std::slice::from_raw_parts(src_ptr.add(i), actual_width);
                row_slice[dl..dl + actual_width].copy_from_slice(src);
                self.mark_row_dirty(row_idx);
            }
            i += actual_width;
        }
    }

    pub fn clear_pending_wrap(&mut self) {
        self.pending_wrap = false;
        if self.is_alt {
            self.alt.state.pending_wrap = false;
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

    /// Resizes both screens. Main scrollback is eagerly reflowed at the
    /// new column width, preserving logical line content. Cursor position
    /// is re-anchored based on its logical offset within the current line.
    pub fn resize(&mut self, new_cols: usize, new_rows: usize) {
        self.cols = new_cols;
        self.rows = new_rows;
        self.alt.resize(new_cols, new_rows);

        if !self.is_alt {
            let ec = self.erase_cell();
            let old_cursor_row = self.cursor_row;
            let old_cursor_col = self.cursor_col;
            let old_viewport_top = self.viewport_top;
            let (new_sb, new_cursor_row, new_cursor_col, new_viewport_top) =
                self.scrollback.reflow(
                    new_cols,
                    ec,
                    old_cursor_row,
                    old_cursor_col,
                    old_viewport_top,
                );
            self.scrollback = Arc::new(new_sb);
            self.cursor_row = new_cursor_row.min(self.scrollback.len().saturating_sub(1));
            self.cursor_col = new_cursor_col.min(new_cols.saturating_sub(1));
            self.saved_col = self.saved_col.min(new_cols.saturating_sub(1));
            self.viewport_top =
                new_viewport_top.min(self.scrollback.len().saturating_sub(self.rows));
        } else {
            self.cursor_col = self.cursor_col.min(new_cols.saturating_sub(1));
            if self.cursor_row >= new_rows {
                self.cursor_row = new_rows.saturating_sub(1);
            }
        }

        self.scroll_region_top = 0;
        self.scroll_region_bottom = new_rows.saturating_sub(1);
        self.margin_left = 0;
        self.margin_right = new_cols.saturating_sub(1);
        self.use_margins = false;
    }
}
