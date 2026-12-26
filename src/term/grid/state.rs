use std::sync::Arc;

use super::{cursor::CursorState, formatting::FormattingState};
use crate::term::scrollback::{Cell, CellExtra, Page, ScrollbackBuffer, WIDE_CONT};

type WritePageCacheEntry = (usize, u64, usize, Arc<Page>);

pub struct GridState {
    pub cols: usize,
    pub rows: usize,
    pub scrollback: Arc<ScrollbackBuffer>,
    pub viewport_top: usize,
    pub last_marked_row: std::cell::Cell<Option<usize>>,
    /// Single-writer page cache `(sb_ptr, epoch, page_logical_start, Arc<Page>)`.
    /// Eliminates `PageList` RwLock acquisitions and `Arc::clone` on 99%+ of
    /// character writes (`write_ascii`, `place_cell`, `erase_chars`).
    write_page_cache: std::cell::RefCell<Option<WritePageCacheEntry>>,
}

impl GridState {
    pub fn new(cols: usize, rows: usize, scrollback_capacity: usize) -> Self {
        Self {
            cols,
            rows,
            scrollback: Arc::new(ScrollbackBuffer::new(cols, rows, scrollback_capacity)),
            viewport_top: 0,
            last_marked_row: std::cell::Cell::new(None),
            write_page_cache: std::cell::RefCell::new(None),
        }
    }

    #[inline]
    fn clear_wrapped_cached(&self, logical: usize) {
        let sb_ptr = Arc::as_ptr(&self.scrollback) as usize;
        let clear_gen = self.scrollback.clear_gen();
        let abs = self.scrollback.first_row() + logical;
        {
            let cache = self.write_page_cache.borrow();
            if let Some((cached_ptr, cached_gen, page_abs_start, ref page)) = *cache
                && cached_ptr == sb_ptr
                && cached_gen == clear_gen
                && abs >= page_abs_start
            {
                let row_in_page = abs - page_abs_start;
                if row_in_page < page.row_count() {
                    page.set_wrapped(row_in_page, false);
                    return;
                }
            }
        }
        self.scrollback.set_wrapped(logical, false);
    }

    #[inline]
    pub(crate) fn with_row_mut_cached<F, R>(
        &self,
        logical: usize,
        dirty_start: usize,
        dirty_end: usize,
        f: F,
    ) -> Option<R>
    where
        F: FnOnce(&mut [Cell]) -> R,
    {
        let sb_ptr = Arc::as_ptr(&self.scrollback) as usize;
        let clear_gen = self.scrollback.clear_gen();
        let abs = self.scrollback.first_row() + logical;
        {
            let cache = self.write_page_cache.borrow();
            if let Some((cached_ptr, cached_gen, page_abs_start, ref page)) = *cache
                && cached_ptr == sb_ptr
                && cached_gen == clear_gen
                && abs >= page_abs_start
            {
                let row_in_page = abs - page_abs_start;
                if row_in_page < page.row_count() {
                    return page.with_row_mut_range(row_in_page, dirty_start, dirty_end, f);
                }
            }
        }
        if let Some((page_abs_start, page)) = self.scrollback.locate_page_abs(logical) {
            let row_in_page = abs.saturating_sub(page_abs_start);
            let res = page.with_row_mut_range(row_in_page, dirty_start, dirty_end, f);
            *self.write_page_cache.borrow_mut() = Some((sb_ptr, clear_gen, page_abs_start, page));
            return res;
        }
        self.scrollback
            .with_row_mut_range(logical, dirty_start, dirty_end, f)
    }

    /// Advances `cursor.row` by one line for an auto-wrap continuation.
    ///
    /// If the cursor is not yet at the bottom of the visible viewport, advances
    /// in-place to `cursor.row + 1` (ensuring the row exists) and marks it
    /// `wrapped = true` instead of pushing a detached row at the bottom of the
    /// scrollback buffer.
    fn advance_wrapped_row(
        &self,
        cursor: &mut CursorState,
        _formatting: &FormattingState,
        scroll_region: (usize, usize),
    ) {
        // Newly allocated continuation rows from auto-wrap must start blank
        // (default background) rather than inheriting the active SGR background
        // color, so wrapping a colored span does not paint unprinted cells all
        // the way to the right margin.
        let sb_len = self.scrollback.len();
        let viewport_start = sb_len.saturating_sub(self.rows);
        let max_bottom = self.rows.saturating_sub(1);
        let (sr_top, sr_bottom) = (scroll_region.0, scroll_region.1.min(max_bottom));
        let screen_bottom = viewport_start + max_bottom;
        let region_bottom = viewport_start + sr_bottom;
        if cursor.row == region_bottom {
            if sr_top == 0 && sr_bottom >= max_bottom {
                cursor.row = self.scrollback.push_blank_wrapped(Cell::BLANK);
            } else {
                self.scroll_region_up(1, sr_top, sr_bottom, self.rows, Cell::BLANK);
                self.scrollback.set_wrapped(region_bottom, true);
                cursor.row = region_bottom;
            }
        } else if cursor.row >= screen_bottom {
            cursor.row = self.scrollback.push_blank_wrapped(Cell::BLANK);
        } else {
            cursor.row += 1;
            while self.scrollback.len() <= cursor.row {
                self.scrollback.push_blank(Cell::BLANK);
            }
            self.scrollback.set_wrapped(cursor.row, true);
        }
        cursor.col = 0;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn place_cell(
        &self,
        cell_info: (Cell, usize, u32, u32),
        cursor: &mut CursorState,
        formatting: &FormattingState,
        extra_table: &mut Vec<CellExtra>,
        auto_wrap: bool,
        insert_mode: bool,
        scroll_region: (usize, usize),
    ) {
        let (cell, w, ul, hyperlink_id) = cell_info;
        let mut was_wrapped = false;
        if cursor.pending_wrap {
            if auto_wrap {
                self.advance_wrapped_row(cursor, formatting, scroll_region);
                was_wrapped = true;
            } else {
                cursor.col = self.cols.saturating_sub(1);
            }
            cursor.pending_wrap = false;
        }
        if insert_mode {
            let col = cursor.col.min(self.cols.saturating_sub(1));
            let count = w.min(self.cols.saturating_sub(col));
            if count > 0 {
                let shift = self.cols - col - count;
                let row_idx = cursor.row;
                self.scrollback.with_row_mut(row_idx, |row| {
                    if shift > 0 {
                        row.copy_within(col..col + shift, col + count);
                    }
                    let ec = formatting.erase_cell();
                    row[col..col + count].fill(ec);
                });
            }
        }
        let c = cursor.col;
        if auto_wrap && w == 2 && c + 1 >= self.cols {
            self.advance_wrapped_row(cursor, formatting, scroll_region);
            cursor.pending_wrap = false;
            was_wrapped = true;
        }
        let wc = cursor.col.min(self.cols.saturating_sub(1));
        let wr = cursor.row;
        if wc == 0 && !was_wrapped {
            self.clear_wrapped_cached(wr);
        }
        let dirty_start = wc;
        let dirty_end = if insert_mode {
            self.cols
        } else {
            (wc + w).min(self.cols)
        };
        let ec = formatting.erase_cell();
        self.with_row_mut_cached(wr, dirty_start, dirty_end, |row| {
            // Clear orphaned wide-char halves if overwriting mid-wide-char.
            if wc > 0 && row[wc].ch == WIDE_CONT {
                row[wc - 1] = ec;
            }
            if wc + w < row.len() && row[wc + w].ch == WIDE_CONT {
                row[wc + w] = ec;
            }
            row[wc] = cell;
            if w == 2 && wc + 1 < self.cols {
                row[wc + 1] = Cell {
                    ch: WIDE_CONT,
                    ..cell
                };
            }
            if ul != 0 || hyperlink_id != 0 {
                let extra = Cell::extra_mut(extra_table, &mut row[wc]);
                extra.underline_color = ul;
                extra.hyperlink_id = hyperlink_id;
            }
        });
        cursor.col = wc + w;
        if cursor.col >= self.cols {
            if auto_wrap {
                cursor.pending_wrap = true;
            } else {
                cursor.col = self.cols.saturating_sub(1);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn write_ascii(
        &self,
        char_info: (char, u32, u32, u16, u32, u32),
        cursor: &mut CursorState,
        formatting: &FormattingState,
        extra_table: &mut Vec<CellExtra>,
        auto_wrap: bool,
        insert_mode: bool,
        scroll_region: (usize, usize),
    ) {
        let (ch, fg, bg, flags, ul, hyperlink_id) = char_info;
        let mut was_wrapped = false;
        if cursor.pending_wrap {
            if auto_wrap {
                self.advance_wrapped_row(cursor, formatting, scroll_region);
                was_wrapped = true;
            } else {
                cursor.col = self.cols.saturating_sub(1);
            }
            cursor.pending_wrap = false;
        }
        if insert_mode {
            let col = cursor.col.min(self.cols.saturating_sub(1));
            let count = 1usize.min(self.cols.saturating_sub(col));
            if count > 0 {
                let shift = self.cols - col - count;
                let row_idx = cursor.row;
                self.scrollback.with_row_mut(row_idx, |row| {
                    if shift > 0 {
                        row.copy_within(col..col + shift, col + count);
                    }
                    let ec = formatting.erase_cell();
                    row[col..col + count].fill(ec);
                });
            }
        }
        let wc = cursor.col.min(self.cols.saturating_sub(1));
        let wr = cursor.row;
        if wc == 0 && !was_wrapped {
            self.clear_wrapped_cached(wr);
        }
        let dirty_start = wc;
        let dirty_end = if insert_mode {
            self.cols
        } else {
            (wc + 1).min(self.cols)
        };
        let ec = formatting.erase_cell();
        self.with_row_mut_cached(wr, dirty_start, dirty_end, |row| {
            if wc > 0 && row[wc].ch == WIDE_CONT {
                row[wc - 1] = ec;
            }
            if wc + 1 < row.len() && row[wc + 1].ch == WIDE_CONT {
                row[wc + 1] = ec;
            }
            row[wc] = Cell {
                ch,
                fg,
                bg,
                flags,
                extra_index: 0,
            };
            if ul != 0 || hyperlink_id != 0 {
                let extra = Cell::extra_mut(extra_table, &mut row[wc]);
                extra.underline_color = ul;
                extra.hyperlink_id = hyperlink_id;
            }
        });
        cursor.col = wc + 1;
        if cursor.col >= self.cols {
            if auto_wrap {
                cursor.pending_wrap = true;
            } else {
                cursor.col = self.cols.saturating_sub(1);
            }
        }
    }

    /// Writes a contiguous slice of printable ASCII bytes (`0x20..=0x7e`) directly
    /// into row slices, amortizing seqlock bumps and `dirty_cols` atomic updates
    /// to once per row instead of once per character (requires `!insert_mode`,
    /// `ul == 0`, `hyperlink_id == 0`).
    #[allow(clippy::too_many_arguments)]
    pub fn write_ascii_slice(
        &self,
        bytes: &[u8],
        fg: u32,
        bg: u32,
        flags: u16,
        cursor: &mut CursorState,
        formatting: &FormattingState,
        auto_wrap: bool,
        scroll_region: (usize, usize),
    ) {
        if bytes.is_empty() || self.cols == 0 {
            return;
        }
        let cols = self.cols;
        let mut offset = 0usize;
        while offset < bytes.len() {
            let mut was_wrapped = false;
            if cursor.pending_wrap {
                if auto_wrap {
                    self.advance_wrapped_row(cursor, formatting, scroll_region);
                    was_wrapped = true;
                } else {
                    cursor.col = cols - 1;
                }
                cursor.pending_wrap = false;
            }

            let wc = cursor.col.min(cols - 1);
            let wr = cursor.row;
            if wc == 0 && !was_wrapped {
                self.scrollback.set_wrapped(wr, false);
            }

            if !auto_wrap && wc == cols - 1 {
                // Non-wrapping right margin: overwrite last column with final byte.
                let last = *bytes.last().unwrap() as char;
                self.with_row_mut_cached(wr, wc, wc + 1, |row| {
                    row[wc] = Cell {
                        ch: last,
                        fg,
                        bg,
                        flags,
                        extra_index: 0,
                    };
                });
                cursor.col = cols - 1;
                return;
            }

            let avail = cols - wc;
            let count = (bytes.len() - offset).min(avail);
            let chunk = &bytes[offset..offset + count];
            let end_col = wc + count;

            let ec = formatting.erase_cell();
            self.with_row_mut_cached(wr, wc, end_col, |row| {
                if wc > 0 && row[wc].ch == WIDE_CONT {
                    row[wc - 1] = ec;
                }
                if end_col < row.len() && row[end_col].ch == WIDE_CONT {
                    row[end_col] = ec;
                }
                for (dst, &b) in row[wc..end_col].iter_mut().zip(chunk.iter()) {
                    *dst = Cell {
                        ch: b as char,
                        fg,
                        bg,
                        flags,
                        extra_index: 0,
                    };
                }
            });

            offset += count;
            cursor.col = end_col;
            if cursor.col >= cols {
                if auto_wrap {
                    cursor.pending_wrap = true;
                } else {
                    cursor.col = cols - 1;
                }
            }
        }
    }

    /// Fast-path bulk writer for UTF-8 strings containing non-combining
    /// characters (ASCII and Unicode) on the main screen when insert mode,
    /// underline color, hyperlinks, and grapheme clustering are inactive.
    ///
    /// Returns the number of leading bytes consumed from `s`. Stops before any
    /// zero-width / combining / control-like character so the caller can handle
    /// that single character via `attach_extender`.
    #[allow(clippy::too_many_arguments)]
    pub fn write_str_fast(
        &self,
        s: &str,
        fg: u32,
        bg: u32,
        flags: u16,
        cursor: &mut CursorState,
        formatting: &FormattingState,
        auto_wrap: bool,
        scroll_region: (usize, usize),
    ) -> usize {
        if s.is_empty() || self.cols == 0 {
            return 0;
        }
        let cols = self.cols;
        let mut byte_pos = 0usize;
        let bytes = s.as_bytes();

        while byte_pos < bytes.len() {
            let mut was_wrapped = false;
            if cursor.pending_wrap {
                if auto_wrap {
                    self.advance_wrapped_row(cursor, formatting, scroll_region);
                    was_wrapped = true;
                } else {
                    cursor.col = cols - 1;
                }
                cursor.pending_wrap = false;
            }

            let wc = cursor.col.min(cols - 1);
            let wr = cursor.row;
            if wc == 0 && !was_wrapped {
                self.clear_wrapped_cached(wr);
            }

            let mut col = wc;
            let mut stop_at_extender = false;
            let mut need_wrap_for_wide = false;
            let start_byte = byte_pos;
            let ec = formatting.erase_cell();

            self.with_row_mut_cached(wr, wc, cols, |row| {
                // If entering the fast path right after a cell with `extra_index`
                // (e.g. a trailing ZWJ from a prior chunk), pause so the caller
                // handles the first character via `attach_extender`.
                if start_byte == 0 && !was_wrapped && wc > 0 && wc <= row.len() {
                    let prev_col = wc - 1;
                    let check_col = if row[prev_col].ch == WIDE_CONT && prev_col > 0 {
                        prev_col - 1
                    } else {
                        prev_col
                    };
                    if row[check_col].extra_index != 0 {
                        stop_at_extender = true;
                        return;
                    }
                }
                for (rel, ch) in s[byte_pos..].char_indices() {
                    let cls = crate::term::scrollback::char_width_class(ch);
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
                        // Non-wrapping right margin: drop wide char at last column.
                        byte_pos = start_byte + rel + ch.len_utf8();
                        continue;
                    }

                    let cell = Cell {
                        ch,
                        fg,
                        bg,
                        flags,
                        extra_index: 0,
                    };
                    if col == wc && wc > 0 && row[wc].ch == WIDE_CONT {
                        row[wc - 1] = ec;
                    }
                    row[col] = cell;
                    if w == 2 {
                        row[col + 1] = Cell {
                            ch: WIDE_CONT,
                            ..cell
                        };
                    }
                    // A wide char we overwrote leaves its continuation orphaned.
                    if col + w < cols && row[col + w].ch == WIDE_CONT {
                        row[col + w] = ec;
                    }
                    col += w;
                    byte_pos = start_byte + rel + ch.len_utf8();

                    if col >= cols {
                        break;
                    }
                }
            });

            if col > wc {
                cursor.col = col;
                if cursor.col >= cols {
                    if auto_wrap {
                        cursor.pending_wrap = true;
                    } else {
                        cursor.col = cols - 1;
                    }
                }
            }

            if need_wrap_for_wide {
                self.advance_wrapped_row(cursor, formatting, scroll_region);
                cursor.pending_wrap = false;
                continue;
            }
            if stop_at_extender || byte_pos == start_byte {
                break;
            }
        }
        byte_pos
    }

    pub fn visible_rows(&self) -> usize {
        self.rows
    }

    pub fn total_rows(&self) -> usize {
        self.scrollback.len() + self.rows
    }

    pub fn logical_to_visual(&self, logical: usize) -> Option<usize> {
        let len = self.scrollback.len();
        let top_logical = len.saturating_sub(self.rows) + self.viewport_top;
        if logical < top_logical || logical >= top_logical + self.rows {
            None
        } else {
            Some(logical - top_logical)
        }
    }

    pub fn scroll_up(&mut self, lines: usize) {
        let max_scroll = self.scrollback.len().saturating_sub(self.rows);
        self.viewport_top = self.viewport_top.saturating_add(lines).min(max_scroll);
    }

    pub fn scroll_down(&mut self, lines: usize) {
        self.viewport_top = self.viewport_top.saturating_sub(lines);
    }

    pub fn scroll_to_bottom(&mut self) {
        self.viewport_top = 0;
    }

    pub fn sync_viewport(&mut self) {
        let sb_len = self.scrollback.len();
        self.viewport_top = sb_len.saturating_sub(self.rows);
    }

    #[inline]
    pub fn mark_row_dirty(&self, logical: usize) {
        if self.last_marked_row.get() == Some(logical) {
            return;
        }
        self.scrollback.mark_row_dirty(logical);
        self.last_marked_row.set(Some(logical));
    }

    pub fn reset_dirty_cache(&self) {
        self.last_marked_row.set(None);
        // A reflowed scrollback is a different buffer with a possibly different
        // column count. Reusing a page from it can index past the new row width.
        self.write_page_cache.borrow_mut().take();
    }

    pub fn ensure_row(&self, cursor: &mut CursorState, formatting: &FormattingState) {
        if cursor.col >= self.cols {
            cursor.col = self.cols.saturating_sub(1);
        }
        let sb_len = self.scrollback.len();
        if sb_len == 0 {
            let ec = formatting.erase_cell();
            self.scrollback.push_blank(ec);
            cursor.row = 0;
            return;
        }
        let needed = cursor.row.saturating_sub(sb_len.saturating_sub(1));
        if needed > 0 {
            let ec = formatting.erase_cell();
            self.scrollback.push_blanks(needed, ec);
        }
    }

    pub fn erase_chars(&self, n: usize, cursor: &CursorState, formatting: &FormattingState) {
        let row_idx = cursor.row;
        let col = cursor.col.min(self.cols.saturating_sub(1));
        let end = (col + n).min(self.cols);
        let ec = formatting.erase_cell();
        self.with_row_mut_cached(row_idx, col, end, |row| {
            if col > 0 && row[col].ch == WIDE_CONT {
                row[col - 1] = ec;
            }
            if end < row.len() && row[end].ch == WIDE_CONT {
                row[end] = ec;
            }
            row[col..end].fill(ec);
        });
    }

    pub fn erase_line(&self, mode: u16, cursor: &CursorState, formatting: &FormattingState) {
        if self.cols == 0 {
            return;
        }
        let row_idx = cursor.row;
        self.scrollback.set_wrapped(row_idx, false);
        let col = cursor.col.min(self.cols - 1);
        let ec = formatting.erase_cell();
        self.scrollback.with_row_mut(row_idx, |row| match mode {
            0 => {
                // If erasing starts on the trailing half of a wide character,
                // blank its orphaned leading half too.
                if col > 0 && row[col].ch == crate::term::scrollback::WIDE_CONT {
                    row[col - 1] = ec;
                }
                row[col..].fill(ec);
            },
            1 => {
                // If erasing ends on the leading half of a wide character,
                // blank its orphaned trailing half too.
                if col + 1 < row.len() && row[col + 1].ch == crate::term::scrollback::WIDE_CONT {
                    row[col + 1] = ec;
                }
                row[..=col].fill(ec);
            },
            _ => row.fill(ec),
        });
    }

    pub fn insert_chars(&self, n: usize, cursor: &CursorState, formatting: &FormattingState) {
        let col = cursor.col.min(self.cols.saturating_sub(1));
        let count = n.min(self.cols.saturating_sub(col));
        if count == 0 {
            return;
        }
        let shift = self.cols - col - count;
        let row_idx = cursor.row;
        self.scrollback.with_row_mut(row_idx, |row| {
            let ec = formatting.erase_cell();
            if col > 0 && row[col].ch == WIDE_CONT {
                row[col - 1] = ec;
            }
            if shift > 0 {
                row.copy_within(col..col + shift, col + count);
                if let Some(last) = row.last_mut()
                    && crate::term::scrollback::char_col_width(last.ch) == 2
                {
                    *last = ec;
                }
            }
            row[col..col + count].fill(ec);
        });
    }

    pub fn delete_chars(&self, n: usize, cursor: &CursorState, formatting: &FormattingState) {
        let col = cursor.col.min(self.cols.saturating_sub(1));
        let count = n.min(self.cols.saturating_sub(col));
        if count == 0 {
            return;
        }
        let shift = self.cols - col - count;
        let row_idx = cursor.row;
        self.scrollback.with_row_mut(row_idx, |row| {
            let ec = formatting.erase_cell();
            if col > 0 && row[col].ch == WIDE_CONT {
                row[col - 1] = ec;
            }
            if shift > 0 {
                if row[col + count].ch == WIDE_CONT {
                    row[col + count] = ec;
                }
                row.copy_within(col + count.., col);
            }
            let len = row.len();
            row[len - count..].fill(ec);
        });
    }

    pub fn scroll_buffer_up(
        &self,
        n: usize,
        cursor: &mut CursorState,
        sb_rows: usize,
        scroll_region_top: usize,
        scroll_region_bottom: usize,
        ec: Cell,
    ) {
        let count = n.max(1);
        let max_bottom = sb_rows.saturating_sub(1);
        let sb_len = self.scrollback.len();
        if scroll_region_top == 0 && scroll_region_bottom >= max_bottom && sb_len >= sb_rows {
            // Full-screen scroll up: push blank lines to scrollback in O(count)
            // instead of shifting every visible row in place.
            let viewport_start = sb_len.saturating_sub(sb_rows);
            let screen_row = cursor.row.saturating_sub(viewport_start).min(max_bottom);
            self.scrollback.push_blanks(count, ec);
            let new_len = self.scrollback.len();
            let new_viewport = new_len.saturating_sub(sb_rows);
            cursor.row = (new_viewport + screen_row).min(new_len.saturating_sub(1));
            return;
        }
        self.scroll_region_up(count, scroll_region_top, scroll_region_bottom, sb_rows, ec);
    }

    pub fn scroll_buffer_down(
        &self,
        n: usize,
        _cursor: &mut CursorState,
        sb_rows: usize,
        scroll_region_top: usize,
        scroll_region_bottom: usize,
        ec: Cell,
    ) {
        let count = n.max(1);
        let bottom = scroll_region_bottom.min(sb_rows.saturating_sub(1));
        let mut sb_len = self.scrollback.len();
        if sb_len == 0 {
            return;
        }
        let viewport_start = sb_len.saturating_sub(sb_rows);
        if viewport_start + scroll_region_top >= sb_len {
            return;
        }
        // When the viewport isn't full yet (sb_len < viewport_start + bottom + 1),
        // grow scrollback into the unused rows below so shifting down pushes
        // existing lines down instead of discarding the bottom `count` lines.
        let target_len = (sb_len + count).min(viewport_start + bottom + 1);
        if target_len > sb_len {
            self.scrollback.push_blanks(target_len - sb_len, ec);
            sb_len = self.scrollback.len();
        }
        let region_top = viewport_start + scroll_region_top;
        let region_bottom = (viewport_start + bottom).min(sb_len.saturating_sub(1));
        if region_top > region_bottom {
            return;
        }
        self.scrollback
            .scroll_region_down(region_top, region_bottom, count, ec);
    }

    /// Scrolls the active scroll region up by `n` lines (moves content up,
    /// blanks the bottom). Used by LF/IND at the bottom of a region.
    pub fn scroll_region_up(&self, n: usize, top: usize, bottom: usize, sb_rows: usize, ec: Cell) {
        let count = n.max(1);
        let sb_len = self.scrollback.len();
        if sb_len == 0 {
            return;
        }
        let viewport_start = sb_len.saturating_sub(sb_rows);
        if viewport_start + top >= sb_len {
            return;
        }
        let region_top = viewport_start + top;
        let region_bottom = (viewport_start + bottom).min(sb_len.saturating_sub(1));
        if region_top > region_bottom {
            return;
        }
        self.scrollback
            .scroll_region_up(region_top, region_bottom, count, ec);
    }

    pub fn rect_fill(
        &self,
        ch: char,
        top: usize,
        left: usize,
        bottom: usize,
        right: usize,
        formatting: &FormattingState,
    ) -> Vec<usize> {
        let t = top.min(self.rows.saturating_sub(1));
        let b = bottom.min(self.rows.saturating_sub(1));
        let l = left.min(self.cols.saturating_sub(1));
        let r = right.min(self.cols.saturating_sub(1));
        if t > b || l > r {
            return Vec::new();
        }
        let sb_len = self.scrollback.len();
        let viewport_start = sb_len.saturating_sub(self.rows);
        let start_row = (viewport_start + t).min(sb_len.saturating_sub(1));
        let end_row = (viewport_start + b).min(sb_len.saturating_sub(1));
        let ec = formatting.erase_cell();
        let mut dirty = Vec::with_capacity(end_row - start_row + 1);
        for row_idx in start_row..=end_row {
            self.scrollback.with_row_mut(row_idx, |row| {
                for cell in &mut row[l..=r] {
                    *cell = Cell { ch, ..ec };
                }
            });
            dirty.push(row_idx);
        }
        dirty
    }

    pub fn rect_copy(
        &self,
        src: (usize, usize, usize, usize),
        dst: (usize, usize),
        rect_buf: &mut Vec<Cell>,
    ) -> Vec<usize> {
        let (src_t, src_l, src_b, src_r) = src;
        let (dst_t, dst_l) = dst;
        let st = src_t.min(self.rows.saturating_sub(1));
        let sb = src_b.min(self.rows.saturating_sub(1));
        let sl = src_l.min(self.cols.saturating_sub(1));
        let sr = src_r.min(self.cols.saturating_sub(1));
        if st > sb || sl > sr {
            return Vec::new();
        }
        let height = sb - st + 1;
        let width = sr - sl + 1;
        let dt = dst_t;
        let dl = dst_l;
        if dt >= self.rows || dl >= self.cols {
            return Vec::new();
        }
        let max_dt = (dt + height - 1).min(self.rows.saturating_sub(1));
        let actual_height = max_dt - dt + 1;
        let actual_width = width.min(self.cols - dl);
        let sb_len = self.scrollback.len();
        let viewport_start = sb_len.saturating_sub(self.rows);
        rect_buf.clear();
        rect_buf.reserve(actual_width * actual_height);
        for row_offset in 0..actual_height {
            let row_idx = (viewport_start + st + row_offset).min(sb_len.saturating_sub(1));
            self.scrollback.with_row(row_idx, |row_slice| {
                rect_buf.extend_from_slice(&row_slice[sl..sl + actual_width]);
            });
        }
        let mut i = 0;
        let mut dirty = Vec::with_capacity(actual_height);
        for row_offset in 0..actual_height {
            let row_idx = (viewport_start + dt + row_offset).min(sb_len.saturating_sub(1));
            if i + actual_width > rect_buf.len() {
                break;
            }
            self.scrollback.with_row_mut(row_idx, |row_slice| {
                row_slice[dl..dl + actual_width].copy_from_slice(&rect_buf[i..i + actual_width]);
            });
            dirty.push(row_idx);
            i += actual_width;
        }
        dirty
    }

    pub fn alignment_test(&self, formatting: &FormattingState) -> Vec<usize> {
        let len = self.scrollback.len();
        let viewport_start = len.saturating_sub(self.rows);
        let ec = formatting.erase_cell();
        let mut dirty = Vec::with_capacity(len.saturating_sub(viewport_start));
        for r in viewport_start..len {
            self.scrollback.with_row_mut(r, |row| {
                row.fill(Cell { ch: 'E', ..ec });
            });
            dirty.push(r);
        }
        dirty
    }

    pub fn insert_lines(
        &self,
        n: usize,
        cursor: &mut CursorState,
        sb_rows: usize,
        scroll_region_top: usize,
        scroll_region_bottom: usize,
        ec: Cell,
    ) {
        let count = n.max(1);
        let bottom = scroll_region_bottom.min(sb_rows.saturating_sub(1));
        let mut sb_len = self.scrollback.len();
        if sb_len == 0 {
            return;
        }
        let viewport_start = sb_len.saturating_sub(sb_rows);
        if viewport_start + scroll_region_top >= sb_len {
            return;
        }
        // When the viewport isn't full yet (sb_len < viewport_start + bottom + 1),
        // grow scrollback into the unused rows below so IL shifts existing lines
        // down instead of discarding the bottom `count` lines.
        let target_len = (sb_len + count).min(viewport_start + bottom + 1);
        if target_len > sb_len {
            self.scrollback.push_blanks(target_len - sb_len, ec);
            sb_len = self.scrollback.len();
        }
        let region_top = viewport_start + scroll_region_top;
        let region_bottom = (viewport_start + bottom).min(sb_len.saturating_sub(1));
        if cursor.row < region_top || cursor.row > region_bottom {
            return;
        }
        self.scrollback
            .scroll_region_down(cursor.row, region_bottom, count, ec);
        cursor.col = 0;
        cursor.pending_wrap = false;
    }

    pub fn delete_lines(
        &self,
        n: usize,
        cursor: &mut CursorState,
        sb_rows: usize,
        scroll_region_top: usize,
        scroll_region_bottom: usize,
        ec: Cell,
    ) {
        let count = n.max(1);
        let bottom = scroll_region_bottom.min(sb_rows.saturating_sub(1));
        let sb_len = self.scrollback.len();
        if sb_len == 0 {
            return;
        }
        let viewport_start = sb_len.saturating_sub(sb_rows);
        if viewport_start + scroll_region_top >= sb_len {
            return;
        }
        let region_top = viewport_start + scroll_region_top;
        let region_bottom = (viewport_start + bottom).min(sb_len.saturating_sub(1));
        if cursor.row < region_top || cursor.row > region_bottom {
            return;
        }
        self.scrollback
            .scroll_region_up(cursor.row, region_bottom, count, ec);
        cursor.col = 0;
        cursor.pending_wrap = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_dirty_cache_clears_stale_write_page_cache() {
        let state = GridState::new(92, 24, 256);
        state.scrollback.push_blank(Cell::BLANK);
        state.with_row_mut_cached(0, 0, 1, |row| row[0] = Cell::BLANK);
        assert!(state.write_page_cache.borrow().is_some());

        state.reset_dirty_cache();

        assert!(state.write_page_cache.borrow().is_none());
    }

    #[test]
    fn stale_write_page_cache_cannot_write_past_new_grid_width() {
        let state = GridState::new(93, 24, 256);
        state.scrollback.push_blank(Cell::BLANK);

        let old_buffer = Arc::new(ScrollbackBuffer::new(92, 24, 256));
        old_buffer.push_blank(Cell::BLANK);
        let (_, old_page) = old_buffer.locate_page_abs(0).expect("old page 0 exists");
        *state.write_page_cache.borrow_mut() = Some((
            Arc::as_ptr(&state.scrollback) as usize,
            state.scrollback.clear_gen(),
            0,
            old_page,
        ));

        state.reset_dirty_cache();

        let result = state.with_row_mut_cached(0, 92, 93, |row| {
            row[92] = Cell::BLANK;
        });
        assert!(result.is_some());
    }
}
