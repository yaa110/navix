pub mod cursor;
pub mod formatting;
pub mod state;

use std::{
    cell::RefCell,
    sync::{Arc, atomic::Ordering},
};

pub use cursor::CursorState;
pub use formatting::FormattingState;
pub use state::GridState;

use crate::term::{
    AlternateScreen,
    scrollback::{self, Cell, CellExtra, LINE_NORMAL, ReflowContext, ScrollbackBuffer},
};

#[derive(Debug, Default)]
pub struct PrependHistoryResult {
    pub added_rows: usize,
    /// Absolute row start and row count for each prepended input line after
    /// wrapping at the current terminal width.
    pub line_spans: Vec<(usize, usize)>,
}

pub struct TerminalGrid {
    pub state: GridState,
    pub cursor: CursorState,
    pub formatting: FormattingState,
    pub alt: AlternateScreen,
    pub insert_mode: bool,
    pub auto_wrap: bool,
    pub sync_output: bool,
    /// Timestamp when Synchronized Output (`CSI ? 2026 h`) was enabled, used
    /// by the PTY worker to enforce a safety flush timeout if an app hangs.
    pub sync_output_since: Option<std::time::Instant>,
    /// Incremented on every `CSI ? 2026 l` completion so back-to-back
    /// synchronized frames still publish at display refresh cadence.
    pub sync_completed_gen: u64,
    pub use_margins: bool,
    pub margin_left: usize,
    pub margin_right: usize,
    pub tab_stops: Vec<bool>,
    pub scroll_region_top: usize,
    pub scroll_region_bottom: usize,
    pub is_alt: bool,
    pub extra_table: Vec<CellExtra>,
    /// Set when an existing `CellExtra` entry is mutated in place (e.g. ZWJ
    /// suffix appended) so the worker republishes even if `extra_table.len()`
    /// did not change.
    pub extra_dirty: bool,
    pub rect_buf: Vec<Cell>,
    pub saved_main_col: usize,
    pub saved_main_row: usize,
    pub reflow_ctx: RefCell<ReflowContext>,
    pub cell_width: f32,
    pub cell_height: f32,
    /// True while inside an active semantic prompt (`OSC 133;A` / `OSC 133;P`)
    /// before command execution (`OSC 133;C`).
    pub prompt_active: bool,
    /// True once the shell has ever emitted an OSC 133 prompt marker. Lets
    /// session serialization distinguish "shell integration active but not at
    /// a prompt" from "no shell integration", avoiding the cursor-row fallback
    /// dropping the newest output line mid-command.
    pub prompt_seen: bool,
    /// True unless the prompt marker explicitly opted out with `redraw=0`.
    pub prompt_redraw: bool,
    /// Logical row where the active primary prompt began.
    pub prompt_start_row: Option<usize>,
    /// Absolute row (`scrollback.first_row() + prompt_start_row`) for the
    /// active prompt start so evictions cannot shift the saved history boundary
    /// into the prompt or drop output rows before it.
    prompt_start_abs: Option<usize>,
    /// True between an OSC 133;A prompt-start mark and the first printable
    /// prompt cell. The first cell's row is the real prompt start, which keeps
    /// leading prompt newlines from swallowing the previous output row.
    pub prompt_pending_start: bool,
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
            state: GridState::new(cols, rows, scrollback_capacity),
            cursor: CursorState::new(),
            formatting: FormattingState::new(),
            alt: AlternateScreen::new(cols, rows),
            insert_mode: false,
            auto_wrap: true,
            sync_output: false,
            sync_output_since: None,
            sync_completed_gen: 0,
            use_margins: false,
            margin_left: 0,
            margin_right: cols.saturating_sub(1),
            tab_stops: (0..cols).map(|c| c % 8 == 0 && c != 0).collect(),
            scroll_region_top: 0,
            scroll_region_bottom: rows.saturating_sub(1),
            is_alt: false,
            extra_table: Vec::new(),
            extra_dirty: false,
            rect_buf: Vec::new(),
            saved_main_col: 0,
            saved_main_row: 0,
            reflow_ctx: RefCell::new(ReflowContext::new(cols * rows)),
            cell_width,
            cell_height,
            prompt_active: false,
            prompt_seen: false,
            prompt_redraw: true,
            prompt_start_row: None,
            prompt_start_abs: None,
            prompt_pending_start: false,
        }
    }

    fn set_prompt_start_logical(&mut self, logical: Option<usize>) {
        self.prompt_start_row = logical;
        self.prompt_start_abs = logical.map(|row| self.state.scrollback.first_row() + row);
    }

    /// Clears any active OSC 133 prompt start marker.
    pub fn clear_prompt_start(&mut self) {
        self.prompt_start_row = None;
        self.prompt_start_abs = None;
    }

    /// Returns the value published to `ScrollbackBuffer::active_prompt_start`:
    /// a non-negative logical row while at an active OSC 133 prompt, `-2` when
    /// integration is active but the shell is not at a prompt, or `-1` when no
    /// OSC 133 integration has been seen (allowing the legacy fallback).
    pub fn published_active_prompt_start(&mut self) -> i64 {
        if let Some(row) = self.active_prompt_start_row() {
            row as i64
        } else if self.prompt_seen {
            -2
        } else {
            -1
        }
    }

    /// Returns the active prompt's current logical row, refreshing it after
    /// scrollback eviction. Use this (instead of reading the raw field) when
    /// publishing or serializing active prompt state.
    pub fn active_prompt_start_row(&mut self) -> Option<usize> {
        let Some(abs) = self.prompt_start_abs else {
            self.prompt_start_row = None;
            return None;
        };
        let first = self.state.scrollback.first_row();
        let len = self.state.scrollback.len();
        let logical = abs.checked_sub(first).filter(|&row| row < len);
        self.prompt_start_row = logical;
        if logical.is_none() {
            self.prompt_start_abs = None;
        }
        logical
    }

    pub fn cols(&self) -> usize {
        self.state.cols
    }

    pub fn rows(&self) -> usize {
        self.state.rows
    }

    pub fn scrollback(&self) -> Arc<ScrollbackBuffer> {
        self.state.scrollback.clone()
    }

    pub fn erase_cell(&self) -> Cell {
        if self.is_alt {
            self.alt.erase_cell()
        } else {
            self.formatting.erase_cell()
        }
    }

    pub fn set_erase_bg(&mut self, bg: u32) {
        self.alt.state.erase_bg = bg;
        self.formatting.erase_bg = bg;
    }

    pub fn active_erase_bg(&self) -> u32 {
        if self.is_alt {
            self.alt.state.erase_bg
        } else {
            self.formatting.erase_bg
        }
    }

    pub fn active_rows(&self) -> usize {
        if self.is_alt {
            self.alt.rows
        } else {
            self.state.rows
        }
    }

    pub fn ensure_row(&mut self) {
        if self.is_alt {
            return;
        }
        self.state.ensure_row(&mut self.cursor, &self.formatting);
    }

    pub fn mark_row_dirty(&self, logical: usize) {
        self.state.mark_row_dirty(logical);
    }

    pub fn reset_dirty_cache(&self) {
        self.state.reset_dirty_cache();
    }

    pub fn sync_viewport(&mut self) {
        if !self.is_alt {
            self.state.sync_viewport();
        }
    }

    fn mark_prompt_start_if_pending(&mut self) {
        if self.prompt_pending_start {
            self.prompt_pending_start = false;
            if !self.is_alt {
                let row = self.cursor.row;
                self.set_prompt_start_logical(Some(row));
            }
        }
    }

    pub fn place_cell(&mut self, cell: Cell, w: usize, ul: u32, hyperlink_id: u32) {
        self.ensure_row();
        self.mark_prompt_start_if_pending();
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
            if w == 2 && self.alt.state.cursor_col + 1 >= self.alt.cols && self.alt.state.auto_wrap
            {
                self.alt.carriage_return();
                self.alt.newline();
                self.alt.state.pending_wrap = false;
            }
            let c = self.alt.state.cursor_col;
            let r = self.alt.state.cursor_row;
            self.alt.advance_cursor(cell);
            if (ul != 0 || hyperlink_id != 0) && c < self.alt.cols {
                let index = self.alt.index(c, r);
                let placed = &mut self.alt.cells[index];
                let extra = Cell::extra_mut(&mut self.extra_table, placed);
                extra.underline_color = ul;
                extra.hyperlink_id = hyperlink_id;
            }
            self.cursor.col = self.alt.state.cursor_col;
            self.cursor.row = self.alt.state.cursor_row;
            self.cursor.pending_wrap = self.alt.state.pending_wrap;
        } else {
            self.state.place_cell(
                (cell, w, ul, hyperlink_id),
                &mut self.cursor,
                &self.formatting,
                &mut self.extra_table,
                self.auto_wrap,
                self.insert_mode,
                (self.scroll_region_top, self.scroll_region_bottom),
            );
        }
    }

    pub fn write_ascii(
        &mut self,
        ch: char,
        fg: u32,
        bg: u32,
        flags: u16,
        ul: u32,
        hyperlink_id: u32,
    ) {
        self.ensure_row();
        self.mark_prompt_start_if_pending();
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
            if self.alt.cols == 0 {
                return;
            }
            let col = self.alt.state.cursor_col.min(self.alt.cols - 1);
            self.alt.state.cursor_col = col;
            self.alt.clear_wide_orphans(col, 1);
            self.alt.set(
                col,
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
                let row = self.alt.state.cursor_row;
                let index = self.alt.index(col, row);
                let placed = &mut self.alt.cells[index];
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
            self.cursor.col = self.alt.state.cursor_col;
            self.cursor.row = self.alt.state.cursor_row;
            self.cursor.pending_wrap = self.alt.state.pending_wrap;
        } else {
            self.state.write_ascii(
                (ch, fg, bg, flags, ul, hyperlink_id),
                &mut self.cursor,
                &self.formatting,
                &mut self.extra_table,
                self.auto_wrap,
                self.insert_mode,
                (self.scroll_region_top, self.scroll_region_bottom),
            );
        }
    }

    /// Fast-path bulk writer for printable ASCII runs when insert mode,
    /// underline color, and hyperlinks are inactive.
    #[inline]
    pub fn write_ascii_slice(&mut self, bytes: &[u8], fg: u32, bg: u32, flags: u16) {
        self.ensure_row();
        if !bytes.is_empty() {
            self.mark_prompt_start_if_pending();
        }
        if self.is_alt {
            self.alt.write_ascii_slice(bytes, fg, bg, flags);
            self.cursor.col = self.alt.state.cursor_col;
            self.cursor.row = self.alt.state.cursor_row;
            self.cursor.pending_wrap = self.alt.state.pending_wrap;
        } else {
            self.state.write_ascii_slice(
                bytes,
                fg,
                bg,
                flags,
                &mut self.cursor,
                &self.formatting,
                self.auto_wrap,
                (self.scroll_region_top, self.scroll_region_bottom),
            );
        }
    }

    /// Fast-path bulk writer for UTF-8 strings on both main and alt screens.
    #[inline]
    pub fn write_str_fast(&mut self, s: &str, fg: u32, bg: u32, flags: u16) -> usize {
        self.ensure_row();
        if !s.is_empty() {
            self.mark_prompt_start_if_pending();
        }
        if self.is_alt {
            let consumed = self.alt.write_str_fast(s, fg, bg, flags);
            self.cursor.col = self.alt.state.cursor_col;
            self.cursor.row = self.alt.state.cursor_row;
            self.cursor.pending_wrap = self.alt.state.pending_wrap;
            consumed
        } else {
            self.state.write_str_fast(
                s,
                fg,
                bg,
                flags,
                &mut self.cursor,
                &self.formatting,
                self.auto_wrap,
                (self.scroll_region_top, self.scroll_region_bottom),
            )
        }
    }

    pub fn push_blanks(&mut self, n: usize) {
        let ec = self.erase_cell();
        self.state.scrollback.push_blanks(n, ec);
    }

    pub fn newline(&mut self) {
        self.newlines(1);
    }

    pub fn newlines(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        self.cursor.pending_wrap = false;
        if self.is_alt {
            self.alt.state.pending_wrap = false;
            let bottom = self
                .alt
                .state
                .scroll_region_bottom
                .min(self.alt.rows.saturating_sub(1));
            if self.alt.state.cursor_row < bottom {
                let room = bottom - self.alt.state.cursor_row;
                if count <= room {
                    self.alt.state.cursor_row += count;
                } else {
                    self.alt.state.cursor_row = bottom;
                    self.alt.scroll_up(count - room);
                }
            } else if self.alt.state.cursor_row == bottom {
                self.alt.scroll_up(count);
            } else {
                let max_row = self.alt.rows.saturating_sub(1);
                self.alt.state.cursor_row = (self.alt.state.cursor_row + count).min(max_row);
            }
            self.cursor.col = self.alt.state.cursor_col;
            self.cursor.row = self.alt.state.cursor_row;
            self.cursor.pending_wrap = self.alt.state.pending_wrap;
        } else {
            let sb_rows = self.state.rows;
            let viewport_start = self.state.scrollback.len().saturating_sub(sb_rows);
            let max_bottom = sb_rows.saturating_sub(1);
            let screen_bottom = viewport_start + max_bottom;
            let region_bottom = viewport_start + self.scroll_region_bottom.min(max_bottom);
            let mut rem = count;
            if self.cursor.row < region_bottom {
                let step = rem.min(region_bottom - self.cursor.row);
                self.cursor.row += step;
                self.ensure_row();
                rem -= step;
            }
            if rem > 0 {
                if self.cursor.row == region_bottom {
                    let ec = self.erase_cell();
                    if self.scroll_region_top == 0 && self.scroll_region_bottom >= max_bottom {
                        // Full-screen scroll: push `rem` blank rows in one batch.
                        if rem == 1 {
                            self.cursor.row = self.state.scrollback.push_blank(ec);
                        } else {
                            self.state.scrollback.push_blanks(rem, ec);
                            self.cursor.row = self.state.scrollback.len().saturating_sub(1);
                        }
                    } else {
                        self.state.scroll_region_up(
                            rem,
                            self.scroll_region_top,
                            self.scroll_region_bottom,
                            sb_rows,
                            ec,
                        );
                        self.cursor.row = region_bottom;
                    }
                } else if self.cursor.row < screen_bottom {
                    let step = rem.min(screen_bottom - self.cursor.row);
                    self.cursor.row += step;
                    self.ensure_row();
                }
            }
        }
    }

    pub fn carriage_return(&mut self) {
        let target = if self.use_margins && self.cursor.col >= self.margin_left {
            self.margin_left
        } else {
            0
        };
        self.cursor.col = target;
        self.cursor.pending_wrap = false;
        if self.is_alt {
            self.alt.state.cursor_col = target;
            self.alt.state.pending_wrap = false;
        }
    }

    pub fn backspace(&mut self) {
        let max_col = self.state.cols.saturating_sub(1);
        let left = if self.use_margins && self.cursor.col >= self.margin_left {
            self.margin_left
        } else {
            0
        };
        // VT100/Ghostty: if pending_wrap is set (cursor.col == cols), clamp to
        // the right margin before stepping left so BS moves from col N to N-1.
        self.cursor.col = self.cursor.col.min(max_col).saturating_sub(1).max(left);
        self.cursor.pending_wrap = false;
        if self.is_alt {
            self.alt.state.cursor_col = self.cursor.col;
            self.alt.state.pending_wrap = false;
        }
    }

    pub fn tab_next(&mut self) {
        if self.is_alt {
            self.alt.tab_next();
            self.cursor.col = self.alt.state.cursor_col;
        } else {
            let col = self.cursor.col;
            let mut found = self.state.cols.saturating_sub(1);
            for c in (col + 1)..self.state.cols {
                if self.tab_stops.get(c).copied().unwrap_or(false) {
                    found = c;
                    break;
                }
            }
            self.cursor.col = found;
        }
    }

    pub fn tab_clear(&mut self, mode: u16) {
        if self.is_alt {
            self.alt.tab_clear(mode);
        } else {
            match mode {
                0 => {
                    if self.cursor.col < self.tab_stops.len() {
                        self.tab_stops[self.cursor.col] = false;
                    }
                },
                2 | 3 => {
                    self.tab_stops.fill(false);
                },
                _ => {},
            }
        }
    }

    pub fn tab_set(&mut self) {
        if self.is_alt {
            self.alt.tab_set();
        } else if self.cursor.col < self.tab_stops.len() {
            self.tab_stops[self.cursor.col] = true;
        }
    }

    /// DECST8C (`CSI ? 5 W`): reset tab stops to every 8 columns.
    pub fn tab_reset_8(&mut self) {
        let cols = self.state.cols;
        self.tab_stops = (0..cols).map(|c| c % 8 == 0 && c != 0).collect();
        self.alt.state.reset_tab_stops(self.alt.cols);
    }

    pub fn tab_prev(&mut self) {
        if self.is_alt {
            self.alt.tab_prev();
            self.cursor.col = self.alt.state.cursor_col;
        } else {
            if self.cursor.col == 0 {
                return;
            }
            let mut found = 0usize;
            for c in (0..self.cursor.col).rev() {
                if self.tab_stops.get(c).copied().unwrap_or(false) {
                    found = c;
                    break;
                }
            }
            self.cursor.col = found;
        }
    }

    pub fn set_line_type(&mut self, line_type: u8) {
        if self.is_alt {
            if self.cursor.row < self.alt.line_types.len() {
                self.alt.line_types[self.cursor.row] = line_type;
                if line_type != LINE_NORMAL {
                    self.alt.has_non_normal_line_type = true;
                }
            }
        } else {
            self.state
                .scrollback
                .set_line_type(self.cursor.row, line_type);
        }
    }

    pub fn get_line_type(&self, row: usize) -> u8 {
        if self.is_alt {
            if row < self.alt.line_types.len() {
                self.alt.line_types[row]
            } else {
                LINE_NORMAL
            }
        } else {
            let sb_len = self.state.scrollback.len();
            if row < sb_len {
                self.state.scrollback.line_type(row)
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
        self.state.erase_chars(n, &self.cursor, &self.formatting);
        self.mark_row_dirty(self.cursor.row);
    }

    pub fn erase_line(&mut self, mode: u16) {
        if self.is_alt {
            self.alt.erase_line(mode);
            return;
        }
        self.state.erase_line(mode, &self.cursor, &self.formatting);
        self.mark_row_dirty(self.cursor.row);
    }

    pub fn erase_display(&mut self, mode: u16) {
        if self.is_alt {
            self.alt.erase_display(mode);
            return;
        }
        if mode == 0 || mode == 1 {
            self.erase_line(mode);
        }
        let sb_len = self.state.scrollback.len().max(self.cursor.row + 1);
        let viewport_top = sb_len.saturating_sub(self.state.rows);
        let cur_row = self.cursor.row;
        match mode {
            0 => {
                for r in (cur_row + 1)..sb_len {
                    self.state
                        .scrollback
                        .with_row_mut(r, |row| row.fill(self.erase_cell()));
                    self.state.scrollback.set_wrapped(r, false);
                    self.mark_row_dirty(r);
                }
            },
            1 => {
                for r in viewport_top..cur_row {
                    self.state
                        .scrollback
                        .with_row_mut(r, |row| row.fill(self.erase_cell()));
                    self.state.scrollback.set_wrapped(r, false);
                    self.mark_row_dirty(r);
                }
            },
            2 => {
                // Preserve visible non-blank content by scrolling it into
                // scrollback (matching Ghostty, iTerm2, Kitty, and XTerm)
                // instead of overwriting history in-place.
                let rows = self.state.rows;
                let ec = self.erase_cell();
                let screen_row = cur_row
                    .saturating_sub(viewport_top)
                    .min(rows.saturating_sub(1));
                let mut last_non_blank: Option<usize> = None;
                for r in (viewport_top..sb_len).rev() {
                    let has_content = self
                        .state
                        .scrollback
                        .with_row(r, |cells| cells.iter().any(|c| !c.is_blank()))
                        .unwrap_or(false);
                    if has_content {
                        last_non_blank = Some(r);
                        break;
                    }
                }
                if let Some(last) = last_non_blank {
                    let new_viewport_top = last + 1;
                    let target_len = new_viewport_top + rows;
                    let actual_len = self.state.scrollback.len();
                    for r in new_viewport_top..actual_len {
                        self.state.scrollback.with_row_mut(r, |row| row.fill(ec));
                        self.state.scrollback.set_wrapped(r, false);
                        self.mark_row_dirty(r);
                    }
                    let to_push = target_len.saturating_sub(actual_len);
                    if to_push > 0 {
                        self.state.scrollback.push_blanks(to_push, ec);
                    }
                    let final_len = self.state.scrollback.len();
                    let final_viewport_top = final_len.saturating_sub(rows);
                    self.reset_dirty_cache();
                    // Mark every row in the new viewport dirty and bump epoch so
                    // DirtyTracker always does a clean full viewport rebuild
                    // instead of ScrollBlit over prior viewport pixels.
                    for r in final_viewport_top..final_len {
                        self.mark_row_dirty(r);
                    }
                    self.state.scrollback.bump_epoch();
                    self.cursor.row =
                        (final_viewport_top + screen_row).min(final_len.saturating_sub(1));
                    self.state.viewport_top = final_viewport_top;
                    self.state
                        .scrollback
                        .reader
                        .store(0, std::sync::atomic::Ordering::Release);
                } else {
                    for r in viewport_top..sb_len {
                        self.state.scrollback.with_row_mut(r, |row| row.fill(ec));
                        self.state.scrollback.set_wrapped(r, false);
                        self.mark_row_dirty(r);
                    }
                }
            },
            3 => {
                // Clear scrollback history but preserve the visible screen.
                let rows = self.state.rows;
                let sb_len = self.state.scrollback.len();
                let viewport_top = sb_len.saturating_sub(rows);
                let cols = self.state.cols;
                let mut row_buf = vec![crate::term::scrollback::Cell::BLANK; cols];
                let mut saved: Vec<(Vec<crate::term::scrollback::Cell>, bool, u8)> = Vec::new();
                for r in viewport_top..sb_len {
                    if self.state.scrollback.read_row(r, &mut row_buf).is_some() {
                        let wrapped = self.state.scrollback.is_wrapped(r);
                        let line_type = self.state.scrollback.line_type(r);
                        saved.push((row_buf.clone(), wrapped, line_type));
                    }
                }
                self.state.scrollback.clear_history();
                self.state
                    .scrollback
                    .reader
                    .store(0, std::sync::atomic::Ordering::Release);
                self.state
                    .scrollback
                    .alt_rows
                    .store(rows, std::sync::atomic::Ordering::Release);
                for (cells, wrapped, line_type) in &saved {
                    let idx = self.state.scrollback.push_row(cells, *wrapped);
                    self.state.scrollback.set_line_type(idx, *line_type);
                }
                // Ensure at least `rows` lines exist.
                let ec = self.erase_cell();
                while self.state.scrollback.len() < rows {
                    self.state.scrollback.push_blank(ec);
                }
                let new_len = self.state.scrollback.len();
                self.cursor.row = self
                    .cursor
                    .row
                    .saturating_sub(viewport_top)
                    .min(new_len.saturating_sub(1));
                self.state.viewport_top = new_len.saturating_sub(rows);
                self.reset_dirty_cache();
                for r in 0..new_len {
                    self.mark_row_dirty(r);
                }
            },
            _ => {},
        }
    }

    pub fn scroll_up(&mut self, n: usize) {
        let count = n.max(1);
        if self.is_alt {
            self.alt.scroll_up(count);
            self.cursor.col = self.alt.state.cursor_col;
            self.cursor.row = self.alt.state.cursor_row;
            self.cursor.pending_wrap = self.alt.state.pending_wrap;
            return;
        }
        let ec = self.erase_cell();
        self.state.scroll_buffer_up(
            n,
            &mut self.cursor,
            self.state.rows,
            self.scroll_region_top,
            self.scroll_region_bottom,
            ec,
        );
    }

    pub fn scroll_down(&mut self, n: usize) {
        let count = n.max(1);
        if self.is_alt {
            self.alt.scroll_down(count);
            self.cursor.col = self.alt.state.cursor_col;
            self.cursor.row = self.alt.state.cursor_row;
            self.cursor.pending_wrap = self.alt.state.pending_wrap;
            return;
        }
        let ec = self.erase_cell();
        self.state.scroll_buffer_down(
            n,
            &mut self.cursor,
            self.state.rows,
            self.scroll_region_top,
            self.scroll_region_bottom,
            ec,
        );
    }

    pub fn insert_lines(&mut self, n: usize) {
        if self.is_alt {
            self.alt.insert_lines(n);
            self.cursor.col = self.alt.state.cursor_col;
            self.cursor.row = self.alt.state.cursor_row;
            self.cursor.pending_wrap = self.alt.state.pending_wrap;
            return;
        }
        let ec = self.erase_cell();
        self.state.insert_lines(
            n,
            &mut self.cursor,
            self.state.rows,
            self.scroll_region_top,
            self.scroll_region_bottom,
            ec,
        );
    }

    pub fn delete_lines(&mut self, n: usize) {
        if self.is_alt {
            self.alt.delete_lines(n);
            self.cursor.col = self.alt.state.cursor_col;
            self.cursor.row = self.alt.state.cursor_row;
            self.cursor.pending_wrap = self.alt.state.pending_wrap;
            return;
        }
        let ec = self.erase_cell();
        self.state.delete_lines(
            n,
            &mut self.cursor,
            self.state.rows,
            self.scroll_region_top,
            self.scroll_region_bottom,
            ec,
        );
    }

    pub fn insert_chars(&mut self, n: usize) {
        if self.is_alt {
            self.alt.insert_chars(n);
            self.cursor.col = self.alt.state.cursor_col;
            return;
        }
        self.ensure_row();
        self.state.insert_chars(n, &self.cursor, &self.formatting);
        self.mark_row_dirty(self.cursor.row);
    }

    pub fn delete_chars(&mut self, n: usize) {
        if self.is_alt {
            self.alt.delete_chars(n);
            self.cursor.col = self.alt.state.cursor_col;
            return;
        }
        self.ensure_row();
        self.state.delete_chars(n, &self.cursor, &self.formatting);
        self.mark_row_dirty(self.cursor.row);
    }

    pub fn save_cursor(&mut self) {
        if self.is_alt {
            // Save only in the alternate screen so alt-screen DECSC/DECRC
            // never clobbers the main screen's saved cursor (used by ?1049h/l).
            self.alt.save_cursor();
        } else {
            let sb_len = self.state.scrollback.len().max(self.cursor.row + 1);
            let viewport_top = sb_len.saturating_sub(self.state.rows);
            self.cursor.saved_col = self.cursor.col;
            self.cursor.saved_row = self.cursor.row.saturating_sub(viewport_top);
        }
    }

    pub fn restore_cursor(&mut self) {
        if self.is_alt {
            self.alt.restore_cursor();
            self.cursor.col = self.alt.state.cursor_col;
            self.cursor.row = self.alt.state.cursor_row;
            self.cursor.pending_wrap = self.alt.state.pending_wrap;
        } else {
            self.cursor.col = self.cursor.saved_col;
            let sb_len = self.state.scrollback.len().max(self.cursor.row + 1);
            let viewport_top = sb_len.saturating_sub(self.state.rows);
            self.cursor.row = viewport_top + self.cursor.saved_row;
            self.ensure_row();
            let sb_len = self.state.scrollback.len();
            if self.cursor.row >= sb_len {
                self.cursor.row = sb_len.saturating_sub(1);
            }
        }
    }

    pub fn enter_alt(&mut self) {
        if self.is_alt {
            return;
        }
        self.saved_main_col = self.cursor.col;
        self.saved_main_row = self.cursor.row;

        let needed = self.state.rows.saturating_sub(self.state.scrollback.len());
        if needed > 0 {
            let ec = self.erase_cell();
            self.state.scrollback.push_blanks(needed, ec);
        }

        self.is_alt = true;
        self.prompt_active = false;
        self.clear_prompt_start();
        self.prompt_pending_start = false;
        self.state.scrollback.is_alt.store(true, Ordering::Release);
        self.state.scrollback.reader.store(0, Ordering::Release);
        self.state.viewport_top = 0;
        self.alt = AlternateScreen::new(self.state.cols, self.state.rows);
        self.cursor.col = 0;
        self.cursor.row = 0;
        self.cursor.pending_wrap = false;
    }

    pub fn exit_alt(&mut self) {
        if !self.is_alt {
            return;
        }

        // If the normal scrollback's columns are out-of-sync, reflow it now!
        if self.state.scrollback.cols() != self.state.cols {
            let old_reader = self.state.scrollback.reader.load(Ordering::Acquire).max(0) as usize;
            let old_len = self.state.scrollback.len();
            let old_viewport_top = old_len
                .saturating_sub(self.state.rows)
                .saturating_sub(old_reader);
            let mut ctx = self.reflow_ctx.borrow_mut();
            let (new_sb, new_saved_main_row, new_saved_main_col, new_viewport_top) =
                scrollback::reflow(
                    &self.state.scrollback,
                    self.state.cols,
                    self.state.rows,
                    self.saved_main_row,
                    self.saved_main_col,
                    old_viewport_top,
                    &mut ctx,
                );

            let old_kb_state = self.state.scrollback.keyboard_state.load(Ordering::Acquire);
            new_sb.copy_runtime_meta_from(&self.state.scrollback);
            self.state.scrollback = Arc::new(new_sb);
            self.state
                .scrollback
                .keyboard_state
                .store(old_kb_state, Ordering::Release);
            self.reset_dirty_cache();
            let new_len = self.state.scrollback.len();
            let max_reader = new_len.saturating_sub(self.state.rows) as i64;
            let new_reader = if old_reader == 0 {
                0
            } else {
                new_len
                    .saturating_sub(self.state.rows)
                    .saturating_sub(new_viewport_top) as i64
            };
            self.state
                .scrollback
                .reader
                .store(new_reader.clamp(0, max_reader), Ordering::Release);

            self.saved_main_row =
                new_saved_main_row.min(self.state.scrollback.len().saturating_sub(1));
            self.saved_main_col = new_saved_main_col.min(self.state.cols.saturating_sub(1));
            self.state.viewport_top =
                new_viewport_top.min(self.state.scrollback.len().saturating_sub(self.state.rows));
        }

        self.is_alt = false;
        self.state.scrollback.is_alt.store(false, Ordering::Release);
        self.state.scrollback.reader.store(0, Ordering::Release);
        self.state.viewport_top = 0;
        self.cursor.col = self.saved_main_col;
        self.cursor.row = self.saved_main_row;
        self.cursor.pending_wrap = false;
        self.alt = AlternateScreen::new(self.state.cols, self.state.rows);
        self.ensure_row();

        let sb_len = self.state.scrollback.len();
        let start_logical = sb_len.saturating_sub(self.state.rows);
        for r in 0..self.state.rows {
            let logical = start_logical + r;
            if logical < sb_len {
                self.mark_row_dirty(logical);
            }
        }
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
        self.cursor.col = col.min(self.state.cols.saturating_sub(1));
        self.cursor.pending_wrap = false;
        if self.is_alt {
            self.alt.state.cursor_col = self.cursor.col;
            self.alt.state.pending_wrap = false;
        }
    }

    pub fn move_cursor_row(&mut self, row: usize) {
        self.cursor.pending_wrap = false;
        if self.is_alt {
            self.alt.state.cursor_row = row.min(self.alt.rows.saturating_sub(1));
            self.alt.state.pending_wrap = false;
            self.cursor.row = self.alt.state.cursor_row;
        } else {
            let sb_len = self.state.scrollback.len().max(self.cursor.row + 1);
            let viewport_top = sb_len.saturating_sub(self.state.rows);
            let clamped_row = row.min(self.state.rows.saturating_sub(1));
            self.cursor.row = viewport_top + clamped_row;
            self.ensure_row();
            self.cursor.row = self
                .cursor
                .row
                .min(self.state.scrollback.len().saturating_sub(1));
        }
    }

    pub fn move_cursor_up(&mut self, n: usize) {
        let n = n.max(1);
        if self.is_alt {
            let top = self.alt.state.scroll_region_top;
            let limit = if self.alt.state.cursor_row >= top {
                top
            } else {
                0
            };
            self.alt.state.cursor_row = self.alt.state.cursor_row.saturating_sub(n).max(limit);
            self.cursor.row = self.alt.state.cursor_row;
            self.alt.state.pending_wrap = false;
        } else {
            let sb_len = self.state.scrollback.len().max(self.cursor.row + 1);
            let viewport_top = sb_len.saturating_sub(self.state.rows);
            let top = viewport_top + self.scroll_region_top;
            let limit = if self.cursor.row >= top {
                top
            } else {
                viewport_top
            };
            self.cursor.row = self.cursor.row.saturating_sub(n).max(limit);
        }
        self.cursor.pending_wrap = false;
    }

    pub fn move_cursor_down(&mut self, n: usize) {
        let n = n.max(1);
        self.cursor.pending_wrap = false;
        if self.is_alt {
            self.alt.state.pending_wrap = false;
            let bottom = self.alt.state.scroll_region_bottom;
            let screen_bottom = self.alt.rows.saturating_sub(1);
            let limit = if self.alt.state.cursor_row <= bottom {
                bottom
            } else {
                screen_bottom
            };
            self.alt.state.cursor_row = (self.alt.state.cursor_row + n).min(limit);
            self.cursor.row = self.alt.state.cursor_row;
        } else {
            let sb_len = self.state.scrollback.len().max(self.cursor.row + 1);
            let viewport_start = sb_len.saturating_sub(self.state.rows);
            let max_bottom = self.state.rows.saturating_sub(1);
            let bottom = viewport_start + self.scroll_region_bottom.min(max_bottom);
            let screen_bottom = viewport_start + max_bottom;
            let limit = if self.cursor.row <= bottom {
                bottom
            } else {
                screen_bottom
            };
            self.cursor.row = (self.cursor.row + n).min(limit);
            self.ensure_row();
        }
    }

    pub fn move_cursor_forward(&mut self, n: usize) {
        let n = n.max(1);
        self.cursor.pending_wrap = false;
        let max_col = self.state.cols.saturating_sub(1);
        let right = if self.use_margins && self.cursor.col <= self.margin_right {
            self.margin_right
        } else {
            max_col
        };
        let new = (self.cursor.col.min(max_col) + n).min(right);
        self.cursor.col = new;
        if self.is_alt {
            self.alt.state.cursor_col = new;
            self.alt.state.pending_wrap = false;
        }
    }

    pub fn move_cursor_backward(&mut self, n: usize) {
        let n = n.max(1);
        let max_col = self.state.cols.saturating_sub(1);
        let left = if self.use_margins && self.cursor.col >= self.margin_left {
            self.margin_left
        } else {
            0
        };
        let start_col = self.cursor.col.min(max_col);
        self.cursor.col = start_col.saturating_sub(n).max(left);
        self.cursor.pending_wrap = false;
        if self.is_alt {
            self.alt.state.cursor_col = self.cursor.col;
            self.alt.state.pending_wrap = false;
        }
    }

    pub fn set_margins(&mut self, left: usize, right: usize) {
        self.margin_left = left.min(self.state.cols.saturating_sub(1));
        self.margin_right = right.min(self.state.cols.saturating_sub(1));
        if self.margin_right <= self.margin_left {
            self.margin_left = 0;
            self.margin_right = self.state.cols.saturating_sub(1);
        }
        if self.is_alt {
            self.alt.state.margin_left = self.margin_left;
            self.alt.state.margin_right = self.margin_right;
            self.alt.state.use_margins = self.use_margins;
        }
    }

    pub fn alignment_test(&mut self) {
        // VT100 DECALN: reset scroll margins, home cursor, and fill screen with 'E'.
        self.scroll_region_top = 0;
        self.scroll_region_bottom = self.state.rows.saturating_sub(1);
        self.margin_left = 0;
        self.margin_right = self.state.cols.saturating_sub(1);
        self.use_margins = false;
        if self.is_alt {
            self.alt
                .set_scroll_region(0, self.alt.rows.saturating_sub(1));
            self.alt.alignment_test();
            self.move_cursor_row(0);
            self.move_cursor_col(0);
            return;
        }
        // Ensure at least `rows` rows exist in scrollback so the entire screen fills.
        let needed = self.state.rows.saturating_sub(self.state.scrollback.len());
        if needed > 0 {
            let ec = self.erase_cell();
            self.state.scrollback.push_blanks(needed, ec);
        }
        for row in self.state.alignment_test(&self.formatting) {
            self.mark_row_dirty(row);
        }
        self.move_cursor_row(0);
        self.move_cursor_col(0);
    }

    pub fn rect_fill(&mut self, ch: char, top: usize, left: usize, bottom: usize, right: usize) {
        if self.is_alt {
            self.alt.rect_fill(ch, top, left, bottom, right);
            return;
        }
        for row in self
            .state
            .rect_fill(ch, top, left, bottom, right, &self.formatting)
        {
            self.mark_row_dirty(row);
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
        for row in self.state.rect_copy(
            (src_t, src_l, src_b, src_r),
            (dst_t, dst_l),
            &mut self.rect_buf,
        ) {
            self.mark_row_dirty(row);
        }
    }

    pub fn clear_pending_wrap(&mut self) {
        if self.cursor.pending_wrap {
            self.cursor.pending_wrap = false;
            let max_col = self.state.cols.saturating_sub(1);
            if self.cursor.col > max_col {
                self.cursor.col = max_col;
            }
        }
        if self.is_alt && self.alt.state.pending_wrap {
            self.alt.state.pending_wrap = false;
            let max_col = self.alt.cols.saturating_sub(1);
            if self.alt.state.cursor_col > max_col {
                self.alt.state.cursor_col = max_col;
            }
        }
    }

    pub fn clamp_to_margins(&self, col: usize) -> usize {
        if self.use_margins {
            col.clamp(self.margin_left, self.margin_right)
        } else {
            col.min(self.state.cols.saturating_sub(1))
        }
    }

    pub fn resize(&mut self, new_cols: usize, new_rows: usize) {
        let new_cols = new_cols.max(1);
        let new_rows = new_rows.max(1);
        let current_prompt_start = if self.is_alt {
            None
        } else {
            self.active_prompt_start_row()
        };
        let mut reflowed_prompt = None;
        let mut ctx = self.reflow_ctx.borrow_mut();
        let old_rows = self.state.rows;
        let old_reader = self.state.scrollback.reader.load(Ordering::Acquire).max(0) as usize;
        let old_len = self.state.scrollback.len();
        // The renderer scrolls with `reader` (distance from the bottom); keep
        // reflow in sync with it instead of using the stale `viewport_top`.
        let old_viewport_top = old_len.saturating_sub(old_rows).saturating_sub(old_reader);

        let old_trailing_blanks = if !self.is_alt {
            old_len.saturating_sub(self.cursor.row + 1)
        } else {
            0
        };
        let has_trailing_blanks_below_cursor =
            !self.is_alt && new_rows < old_rows && old_trailing_blanks > 0;

        if new_cols == self.state.cols && !has_trailing_blanks_below_cursor {
            self.state.rows = new_rows;
            self.state
                .scrollback
                .alt_rows
                .store(new_rows, Ordering::Release);
            let max_reader = self.state.scrollback.len().saturating_sub(new_rows) as i64;
            let new_reader = if old_reader == 0 {
                0
            } else {
                old_len
                    .saturating_sub(new_rows)
                    .saturating_sub(old_viewport_top) as i64
            };
            self.state
                .scrollback
                .reader
                .store(new_reader.clamp(0, max_reader), Ordering::Release);

            if !self.is_alt {
                self.cursor.row = self
                    .cursor
                    .row
                    .min(self.state.scrollback.len().saturating_sub(1));
            } else {
                self.saved_main_row = self
                    .saved_main_row
                    .min(self.state.scrollback.len().saturating_sub(1));
            }
        } else if self.is_alt {
            // Reflow the page-backed history. Alt-screen cells live in the
            // separate fast alt buffer; preserve them via `alt.resize` below
            // and re-publish them afterwards.
            let (new_sb, new_saved_main_row, new_saved_main_col, _) = scrollback::reflow(
                &self.state.scrollback,
                new_cols,
                new_rows,
                self.saved_main_row,
                self.saved_main_col,
                old_viewport_top,
                &mut ctx,
            );

            let old_kb_state = self.state.scrollback.keyboard_state.load(Ordering::Acquire);
            new_sb.copy_runtime_meta_from(&self.state.scrollback);
            self.state.scrollback = Arc::new(new_sb);
            self.state
                .scrollback
                .keyboard_state
                .store(old_kb_state, Ordering::Release);
            self.reset_dirty_cache();

            self.state.cols = new_cols;
            self.state.rows = new_rows;
            self.saved_main_row =
                new_saved_main_row.min(self.state.scrollback.len().saturating_sub(1));
            self.saved_main_col = new_saved_main_col.min(new_cols.saturating_sub(1));
            self.cursor.saved_col = self.cursor.saved_col.min(new_cols.saturating_sub(1));
            self.state
                .scrollback
                .alt_rows
                .store(new_rows, Ordering::Release);
            self.state.scrollback.is_alt.store(true, Ordering::Release);
        } else {
            let active_prompt = if self.prompt_active && self.prompt_redraw {
                current_prompt_start.filter(|&r| {
                    r <= self.cursor.row && self.cursor.row.saturating_sub(r) < old_rows
                })
            } else {
                None
            };
            let out = scrollback::reflow_with_prompt(
                &self.state.scrollback,
                new_cols,
                new_rows,
                self.cursor.row,
                self.cursor.col,
                old_viewport_top,
                active_prompt,
                &mut ctx,
            );
            let new_sb = out.buffer;
            let new_cursor_row = out.cursor_row;
            let new_cursor_col = out.cursor_col;
            let new_viewport_top = out.viewport_top;
            reflowed_prompt = active_prompt.map(|_| out.prompt_start);

            let old_kb_state = self.state.scrollback.keyboard_state.load(Ordering::Acquire);
            new_sb.copy_runtime_meta_from(&self.state.scrollback);
            // If the live viewport had trailing blank rows below the cursor
            // (e.g. after `clear` / `Ctrl+L` with scrollback history above),
            // preserve enough blank padding so the prompt stays anchored at
            // `new_viewport_top` instead of jumping to the bottom of the pane.
            if old_reader == 0 && old_trailing_blanks > 0 && new_viewport_top > 0 {
                let needed = (new_viewport_top + new_rows).saturating_sub(new_sb.len());
                let pad = needed.min(old_trailing_blanks);
                if pad > 0 {
                    new_sb.push_blanks(pad, self.erase_cell());
                }
            }
            self.state.scrollback = Arc::new(new_sb);
            self.state
                .scrollback
                .keyboard_state
                .store(old_kb_state, Ordering::Release);
            self.reset_dirty_cache();

            let new_len = self.state.scrollback.len();
            self.state.cols = new_cols;
            self.state.rows = new_rows;
            self.cursor.row = new_cursor_row.min(new_len.saturating_sub(1));
            self.cursor.col = new_cursor_col.min(new_cols.saturating_sub(1));
            self.cursor.saved_col = self.cursor.saved_col.min(new_cols.saturating_sub(1));

            // Preserve the scroll position across reflow. If the user was at
            // the bottom, stay at the bottom; otherwise translate the old
            // viewport row into the new wrapped grid.
            let max_reader = new_len.saturating_sub(new_rows) as i64;
            let new_reader = if old_reader == 0 {
                0
            } else {
                new_len
                    .saturating_sub(new_rows)
                    .saturating_sub(new_viewport_top) as i64
            };
            self.state
                .scrollback
                .reader
                .store(new_reader.clamp(0, max_reader), Ordering::Release);
            self.state.viewport_top = new_viewport_top.min(new_len.saturating_sub(new_rows));
        }

        // Apply the row/column count to the alternate grid while preserving
        // its contents (previously this blanked the alt screen).
        drop(ctx);
        if let Some(prompt_start) = reflowed_prompt {
            self.set_prompt_start_logical(prompt_start);
        }
        self.alt.resize(new_cols, new_rows);
        self.state
            .scrollback
            .alt_rows
            .store(new_rows, Ordering::Release);

        // Keep the published/published cursor in sync with the active screen
        // and update the shared alt buffer used by the renderer.
        if self.is_alt {
            self.cursor.row = self.alt.state.cursor_row;
            self.cursor.col = self.alt.state.cursor_col;
            // The renderer iterates `alt_rows` logical rows; make sure the
            // page-backed buffer has at least that many rows.
            let len = self.state.scrollback.len();
            if len < new_rows {
                let ec = self.erase_cell();
                self.state.scrollback.push_blanks(new_rows - len, ec);
            }
            self.sync_alt_to_scrollback();
        } else {
            let reader = self.state.scrollback.reader.load(Ordering::Acquire).max(0) as usize;
            self.state.viewport_top = self
                .state
                .scrollback
                .len()
                .saturating_sub(new_rows)
                .saturating_sub(reader);
        }

        self.scroll_region_top = 0;
        self.scroll_region_bottom = new_rows.saturating_sub(1);
        self.margin_left = 0;
        self.margin_right = new_cols.saturating_sub(1);
        self.use_margins = false;
        self.tab_stops = (0..new_cols).map(|c| c % 8 == 0 && c != 0).collect();
    }

    /// Prepends plain-text history lines above any content already written to
    /// the scrollback buffer (e.g. a newly-spawned shell's first prompt),
    /// shifting cursor and prompt row indices accordingly.
    pub fn prepend_history(&mut self, lines: &[String]) -> PrependHistoryResult {
        if lines.is_empty() {
            return PrependHistoryResult::default();
        }
        use unicode_width::UnicodeWidthChar;

        let cols = self.state.cols.max(1);
        let rows = self.state.rows.max(1);
        let old_prompt_start = self.active_prompt_start_row();
        let old_sb = Arc::clone(&self.state.scrollback);
        let new_sb = scrollback::ScrollbackBuffer::new(cols, rows, old_sb.capacity());
        let mut line_spans = Vec::with_capacity(lines.len());

        let mut row_buf = Vec::with_capacity(cols);
        for line in lines {
            let line_start_abs = new_sb.len() + new_sb.first_row();
            let mut line_row_count = 0usize;
            row_buf.clear();
            let mut col = 0usize;
            let mut wrapped = false;
            let (mut fg, mut bg, mut ul, mut flags) = (0u32, 0u32, 0u32, 0u16);
            let mut chars = line.chars().peekable();
            while let Some(ch) = chars.next() {
                if ch == '\x1b' {
                    // Interpret `CSI ... m`; drop any other escape sequence.
                    if chars.peek() == Some(&'[') {
                        chars.next();
                        let mut seq = String::new();
                        let mut valid = false;
                        while let Some(&c) = chars.peek() {
                            if c == 'm' {
                                chars.next();
                                valid = true;
                                break;
                            }
                            if c.is_ascii_digit() || c == ';' || c == ':' {
                                seq.push(c);
                                chars.next();
                            } else {
                                break;
                            }
                        }
                        if valid {
                            apply_sgr(&seq, &mut fg, &mut bg, &mut ul, &mut flags);
                        }
                    }
                    continue;
                }
                if ch == '\r' || ch == '\n' {
                    continue;
                }
                let w = ch.width().unwrap_or(1).max(1);
                if col + w > cols && !row_buf.is_empty() {
                    row_buf.resize(cols, Cell::BLANK);
                    new_sb.push_row(&row_buf[..cols], wrapped);
                    line_row_count += 1;
                    row_buf.clear();
                    col = 0;
                    wrapped = true;
                }
                let mut cell = Cell {
                    ch,
                    fg,
                    bg,
                    flags,
                    extra_index: 0,
                };
                if ul != 0 {
                    let extra = Cell::extra_mut(&mut self.extra_table, &mut cell);
                    extra.underline_color = ul;
                }
                row_buf.push(cell);
                if w == 2 && col + 1 < cols {
                    row_buf.push(Cell {
                        ch: scrollback::WIDE_CONT,
                        ..cell
                    });
                    col += 2;
                } else {
                    col += 1;
                }
            }
            row_buf.resize(cols, Cell::BLANK);
            new_sb.push_row(&row_buf[..cols], wrapped);
            line_row_count += 1;
            line_spans.push((line_start_abs, line_row_count));
        }

        let added_rows: usize = line_spans.iter().map(|&(_, count)| count).sum();
        let old_len = old_sb.len();
        // Trim trailing empty screen-padding rows below the live cursor so the
        // restored history sits immediately above the live prompt at the bottom
        // of the viewport instead of pushing the prompt to row 0 with a blank
        // screen underneath.
        let min_keep = if !self.is_alt {
            (self.cursor.row + 1).min(old_len)
        } else {
            (self.saved_main_row + 1).min(old_len)
        };
        let mut copy_end = old_len;
        let mut copy_buf = vec![Cell::BLANK; cols];
        while copy_end > min_keep {
            copy_buf.fill(Cell::BLANK);
            let is_blank = old_sb
                .read_row(copy_end - 1, &mut copy_buf)
                .is_none_or(|_| copy_buf.iter().all(|c| c.is_blank()));
            if is_blank {
                copy_end -= 1;
            } else {
                break;
            }
        }
        for r in 0..copy_end {
            copy_buf.fill(Cell::BLANK);
            if let Some((is_wrapped, line_type)) = old_sb.read_row(r, &mut copy_buf) {
                let idx = new_sb.push_row(&copy_buf[..cols], is_wrapped);
                if line_type != scrollback::LINE_NORMAL {
                    new_sb.set_line_type(idx, line_type);
                }
            }
        }
        // If the restored shell has not written anything yet, the old
        // scrollback is empty. Materialize a blank cursor row below the
        // restored history so the first prompt writes there instead of
        // overwriting the last restored non-prompt line.
        let appended_cursor_row = copy_end == 0;
        if appended_cursor_row {
            new_sb.push_blank(self.erase_cell());
        }

        let total_pushed = added_rows + copy_end + usize::from(appended_cursor_row);
        let final_len = new_sb.len();
        let evicted = total_pushed.saturating_sub(final_len);

        let old_kb = old_sb.keyboard_state.load(Ordering::Acquire);
        let old_reader = old_sb.reader.load(Ordering::Acquire);
        let old_is_alt = old_sb.is_alt.load(Ordering::Acquire);
        new_sb.keyboard_state.store(old_kb, Ordering::Release);
        new_sb.copy_runtime_meta_from(&old_sb);
        new_sb.alt_rows.store(rows, Ordering::Release);
        new_sb.is_alt.store(old_is_alt, Ordering::Release);
        let max_reader = final_len.saturating_sub(rows) as i64;
        new_sb
            .reader
            .store(old_reader.clamp(0, max_reader), Ordering::Release);
        new_sb.bump_epoch();

        self.state.scrollback = Arc::new(new_sb);
        self.reset_dirty_cache();

        if !self.is_alt {
            self.cursor.row = (self.cursor.row + added_rows)
                .saturating_sub(evicted)
                .min(final_len.saturating_sub(1));
        } else {
            self.saved_main_row = (self.saved_main_row + added_rows)
                .saturating_sub(evicted)
                .min(final_len.saturating_sub(1));
        }
        let prompt_start_row = old_prompt_start.map(|r| {
            (r + added_rows)
                .saturating_sub(evicted)
                .min(final_len.saturating_sub(1))
        });
        self.set_prompt_start_logical(prompt_start_row);
        let reader = self.state.scrollback.reader.load(Ordering::Acquire).max(0) as usize;
        self.state.viewport_top = final_len.saturating_sub(rows).saturating_sub(reader);
        PrependHistoryResult {
            added_rows,
            line_spans,
        }
    }

    pub fn sync_alt_to_scrollback(&mut self) {
        if !self.is_alt {
            return;
        }
        let rows = self.state.rows;
        let sb_len = self.state.scrollback.len();
        let start_logical = sb_len.saturating_sub(rows);
        self.state.scrollback.sync_alt_rows(
            &self.alt.cells,
            &self.alt.row_map,
            &mut self.alt.dirty_rows,
            &mut self.alt.dirty_overflow,
            rows,
            start_logical,
            sb_len,
        );
    }

    pub fn get_cell(&self, col: usize, row: usize) -> Cell {
        if self.is_alt {
            *self.alt.get(col, row)
        } else {
            self.state
                .scrollback
                .with_row(row, |row_slice| {
                    row_slice.get(col).copied().unwrap_or(Cell::BLANK)
                })
                .unwrap_or(Cell::BLANK)
        }
    }

    pub fn set_cell(&mut self, col: usize, row: usize, cell: Cell) {
        if self.is_alt {
            self.alt.set(col, row, cell);
        } else {
            self.state.scrollback.with_row_mut(row, |row_slice| {
                row_slice[col] = cell;
            });
            self.mark_row_dirty(row);
        }
    }
}

/// Applies one SGR style snapshot emitted by session history serialization
/// to the given style state.
fn apply_sgr(seq: &str, fg: &mut u32, bg: &mut u32, ul: &mut u32, flags: &mut u16) {
    // Saved history writes each SGR sequence as a complete style snapshot
    // (colors plus all active attributes). Clear attributes first so older
    // saved histories that omitted explicit disable codes do not leak
    // underlines/other flags into later text.
    *ul = 0;
    *flags = 0;
    let params: Vec<&str> = seq.split(';').collect();
    let mut i = 0;
    while i < params.len() {
        let (base, sub) = match params[i].split_once(':') {
            Some((base, sub)) => (base, Some(sub)),
            None => (params[i], None),
        };
        let p: u16 = if base.is_empty() {
            0
        } else {
            base.parse().unwrap_or(0)
        };
        match p {
            0 => {
                *fg = 0;
                *bg = 0;
                *ul = 0;
                *flags = 0;
            },
            1 => *flags |= scrollback::FLAG_BOLD,
            2 => *flags |= scrollback::FLAG_DIM,
            3 => *flags |= scrollback::FLAG_ITALIC,
            4 => {
                *flags &= !(scrollback::FLAG_UNDERLINE
                    | scrollback::FLAG_DOUBLE_UNDERLINE
                    | scrollback::FLAG_CURLY_UNDERLINE
                    | scrollback::FLAG_DOTTED_UNDERLINE
                    | scrollback::FLAG_DASHED_UNDERLINE);
                *flags |= match sub {
                    Some("2") => scrollback::FLAG_DOUBLE_UNDERLINE,
                    Some("3") => scrollback::FLAG_CURLY_UNDERLINE,
                    Some("4") => scrollback::FLAG_DOTTED_UNDERLINE,
                    Some("5") => scrollback::FLAG_DASHED_UNDERLINE,
                    _ => scrollback::FLAG_UNDERLINE,
                };
            },
            5 => *flags |= scrollback::FLAG_BLINK,
            6 => *flags |= scrollback::FLAG_RAPID_BLINK,
            7 => *flags |= scrollback::FLAG_INVERSE,
            8 => *flags |= scrollback::FLAG_HIDDEN,
            9 => *flags |= scrollback::FLAG_STRIKETHROUGH,
            21 => {
                *flags &= !(scrollback::FLAG_UNDERLINE
                    | scrollback::FLAG_CURLY_UNDERLINE
                    | scrollback::FLAG_DOTTED_UNDERLINE
                    | scrollback::FLAG_DASHED_UNDERLINE);
                *flags |= scrollback::FLAG_DOUBLE_UNDERLINE;
            },
            22 => *flags &= !(scrollback::FLAG_BOLD | scrollback::FLAG_DIM),
            23 => *flags &= !scrollback::FLAG_ITALIC,
            24 => {
                *flags &= !(scrollback::FLAG_UNDERLINE
                    | scrollback::FLAG_DOUBLE_UNDERLINE
                    | scrollback::FLAG_CURLY_UNDERLINE
                    | scrollback::FLAG_DOTTED_UNDERLINE
                    | scrollback::FLAG_DASHED_UNDERLINE);
            },
            25 => *flags &= !(scrollback::FLAG_BLINK | scrollback::FLAG_RAPID_BLINK),
            27 => *flags &= !scrollback::FLAG_INVERSE,
            28 => *flags &= !scrollback::FLAG_HIDDEN,
            29 => *flags &= !scrollback::FLAG_STRIKETHROUGH,
            30..=37 => *fg = scrollback::encode_palette((p - 30) as u8),
            38 | 48 => {
                let is_fg = p == 38;
                if let Some(color) = parse_extended_color(&params, &mut i) {
                    if is_fg {
                        *fg = color;
                    } else {
                        *bg = color;
                    }
                }
            },
            39 => *fg = 0,
            40..=47 => *bg = scrollback::encode_palette((p - 40) as u8),
            49 => *bg = 0,
            58 => {
                if let Some(color) = parse_extended_color(&params, &mut i) {
                    *ul = color;
                }
            },
            59 => *ul = 0,
            51 => *flags |= scrollback::FLAG_FRAMED,
            52 => *flags |= scrollback::FLAG_ENCIRCLED,
            53 => *flags |= scrollback::FLAG_OVERLINED,
            54 => *flags &= !(scrollback::FLAG_FRAMED | scrollback::FLAG_ENCIRCLED),
            55 => *flags &= !scrollback::FLAG_OVERLINED,
            90..=97 => *fg = scrollback::encode_palette((p - 90 + 8) as u8),
            100..=107 => *bg = scrollback::encode_palette((p - 100 + 8) as u8),
            _ => {},
        }
        i += 1;
    }
}

/// Parses `5;n` (256-color) or `2;r;g;b` (truecolor) following a `38`/`48`
/// parameter, advancing `i` past the consumed parameters.
fn parse_extended_color(params: &[&str], i: &mut usize) -> Option<u32> {
    match *params.get(*i + 1)? {
        "5" => {
            let n: u8 = params.get(*i + 2)?.parse().ok()?;
            *i += 2;
            Some(scrollback::encode_palette(n))
        },
        "2" => {
            let r: u8 = params.get(*i + 2)?.parse().ok()?;
            let g: u8 = params.get(*i + 3)?.parse().ok()?;
            let b: u8 = params.get(*i + 4)?.parse().ok()?;
            *i += 4;
            Some(scrollback::encode_rgb(r, g, b))
        },
        _ => None,
    }
}
