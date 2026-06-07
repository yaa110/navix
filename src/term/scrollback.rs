use std::{
    cell::UnsafeCell,
    mem, ptr,
    sync::atomic::{AtomicU16, AtomicU64, AtomicUsize, Ordering},
    thread,
};

use unicode_width::UnicodeWidthChar;

use crate::term::cell::Cell;

const SEQ_MASK: u16 = 0x1fff;
const WRAPPED_BIT: u16 = 0x8000;
const READ_SPIN_LIMIT: u32 = 1024;
const READ_YIELD_LIMIT: u32 = 4;

/// Line type constants for double-width/height line support (VT100 ESC # sequences).
pub const LINE_NORMAL: u8 = 0;
pub const LINE_DWL: u8 = 1;
pub const LINE_DHL_TOP: u8 = 2;
pub const LINE_DHL_BOTTOM: u8 = 3;

/// Lock-free SPSC ring buffer storing terminal line history as a flat
/// contiguous cell array.
///
/// Each physical row occupies exactly `cols` cells in the buffer. The
/// soft-wrap flag (packed with the seqlock) doubles as the logical line
/// boundary marker: unwrapped rows start new logical lines, wrapped rows
/// are auto-wrap continuations.
///
/// Eager reflow on resize preserves O(1) grid access by rebuilding the
/// entire cell buffer at the new width in a single pass using bulk
/// `ptr::copy_nonoverlapping`.
#[derive(Debug)]
pub struct ScrollbackBuffer {
    cells: Box<[UnsafeCell<Cell>]>,
    line_types: Box<[u8]>,
    state: Box<[AtomicU16]>,
    head: AtomicUsize,
    len: AtomicUsize,
    capacity: usize,
    cols: usize,
    /// Packed dirty bits: 1 bit per physical row, 64 rows per u64.
    /// Writer sets via fetch_or, reader atomically swaps each word to 0.
    dirty_rows: Vec<AtomicU64>,
}

/// A row view returned by the seqlock-protected `read_row`.
///
/// TODO: The renderer should use `line_type` to determine display:
/// - `LINE_NORMAL` (0): Normal character width, normal row height
/// - `LINE_DWL` (1): Render each cell at 2× column width (double-width line)
/// - `LINE_DHL_TOP` (2): Render top half of double-height cell at normal width
/// - `LINE_DHL_BOTTOM` (3): Render bottom half of double-height cell at normal width
pub struct RowView<'a> {
    pub cells: &'a [Cell],
    pub wrapped: bool,
    pub line_type: u8,
}

impl ScrollbackBuffer {
    pub fn new(cols: usize, capacity: usize) -> Self {
        let n = capacity * cols;

        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            v.push(UnsafeCell::new(Cell::BLANK));
        }

        let mut lt = vec![0u8; capacity];
        lt.fill(LINE_NORMAL);

        let mut s = Vec::with_capacity(capacity);
        for _ in 0..capacity {
            s.push(AtomicU16::new(0));
        }

        let dirty_words = (capacity + 63) / 64;
        let mut dirty_rows = Vec::with_capacity(dirty_words);
        for _ in 0..dirty_words {
            dirty_rows.push(AtomicU64::new(0));
        }

        Self {
            cells: v.into_boxed_slice(),
            line_types: lt.into_boxed_slice(),
            state: s.into_boxed_slice(),
            head: AtomicUsize::new(0),
            len: AtomicUsize::new(0),
            capacity,
            cols,
            dirty_rows,
        }
    }

    /// Publishes the head index for the renderer.
    pub fn head(&self) -> usize {
        self.head.load(Ordering::Relaxed)
    }

    /// Number of dirty-bit words (one u64 per 64 physical rows).
    pub fn dirty_rows_len(&self) -> usize {
        self.dirty_rows.len()
    }

    /// Mark a physical row as dirty. Called by the PTY writer thread
    /// after cell data has been committed (seqlock released).
    pub fn mark_row_dirty(&self, phys: usize) {
        let word = phys / 64;
        let bit = phys % 64;
        self.dirty_rows[word].fetch_or(1u64 << bit, Ordering::Release);
    }

    /// Atomically read and clear a dirty-bit word. Called by the renderer.
    pub fn flush_dirty_row(&self, word: usize) -> u64 {
        self.dirty_rows[word].swap(0, Ordering::AcqRel)
    }

    /// Converts a logical row index to a physical index.
    /// Returns None if the logical index is out of bounds.
    pub fn logical_to_phys(&self, logical: usize) -> Option<usize> {
        let len = self.len.load(Ordering::Acquire);
        if logical >= len {
            return None;
        }

        let head = self.head.load(Ordering::Acquire);
        Some(Self::phys(head, logical, self.capacity))
    }

    pub fn row_bytes(cols: usize) -> usize {
        cols * mem::size_of::<Cell>() + mem::size_of::<AtomicU16>()
    }

    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.len.load(Ordering::Acquire)
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn clear_history(&self) {
        self.head.store(0, Ordering::Release);
        self.len.store(0, Ordering::Release);
    }

    fn phys(head: usize, logical: usize, capacity: usize) -> usize {
        (head + logical) % capacity
    }

    /// True if this row starts a new logical line (is NOT an auto-wrap continuation).
    pub fn is_logical_start(&self, logical: usize) -> bool {
        let len = self.len();
        if logical >= len {
            return false;
        }
        if logical == 0 {
            return true;
        }
        !self.is_wrapped(logical)
    }

    /// Appends a blank row and returns its logical index. Unwrapped
    /// (logical line start). Used by newline/LF operations.
    pub fn push_blank(&self, ec: Cell) -> usize {
        let (head, phys, is_new) = self.advance_head();
        self.write_row_blank(phys, ec, false);
        std::sync::atomic::fence(Ordering::Release);
        if is_new {
            self.len.fetch_add(1, Ordering::Release)
        } else {
            self.head.store(head.wrapping_add(1), Ordering::Release);
            self.capacity - 1
        }
    }

    /// Appends a blank row with the wrapped flag set. Used by auto-wrap
    /// continuations so that `is_logical_start` returns false for this row.
    pub fn push_blank_wrapped(&self, ec: Cell) -> usize {
        let (head, phys, is_new) = self.advance_head();
        self.write_row_blank(phys, ec, true);
        std::sync::atomic::fence(Ordering::Release);
        if is_new {
            self.len.fetch_add(1, Ordering::Release)
        } else {
            self.head.store(head.wrapping_add(1), Ordering::Release);
            self.capacity - 1
        }
    }

    /// Appends cells; `wrapped` controls the soft-wrap flag (and thus
    /// whether this row is a logical line start).
    pub fn push_row(&self, cells: &[Cell], wrapped: bool) -> usize {
        let (head, phys, is_new) = self.advance_head();
        self.write_row(phys, cells, wrapped);
        std::sync::atomic::fence(Ordering::Release);
        if is_new {
            self.len.fetch_add(1, Ordering::Release)
        } else {
            self.head.store(head.wrapping_add(1), Ordering::Release);
            self.capacity - 1
        }
    }

    pub fn set_wrapped(&self, logical: usize, wrapped: bool) {
        let head = self.head.load(Ordering::Relaxed);
        let phys = Self::phys(head, logical, self.capacity);
        let state = self.state[phys].load(Ordering::Relaxed);
        let new = if wrapped {
            state | WRAPPED_BIT
        } else {
            state & !WRAPPED_BIT
        };
        self.state[phys].store(new, Ordering::Release);
    }

    /// Batch-append `n` blank rows (logical line starts).
    pub fn push_blanks(&self, n: usize, ec: Cell) {
        let n = n.min(self.capacity);
        if n == 0 {
            return;
        }
        let len = self.len.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Relaxed);
        let available = self.capacity - len;

        let (add, overwrite) = if n <= available {
            (n, 0)
        } else {
            (available, n - available)
        };

        let add_start = (head + len) % self.capacity;
        for i in 0..add {
            let phys = (add_start + i) % self.capacity;
            let seq = self.state[phys].load(Ordering::Relaxed) & SEQ_MASK;
            self.state[phys].store(seq.wrapping_add(1), Ordering::Release);
            Self::fill_blank_row(&self.cells, phys, self.cols, ec);
            let final_seq = seq.wrapping_add(2) & SEQ_MASK;
            self.state[phys].store(final_seq, Ordering::Release);
            self.mark_row_dirty(phys);
        }

        for i in 0..overwrite {
            let phys = (head + i) % self.capacity;
            let seq = self.state[phys].load(Ordering::Relaxed) & SEQ_MASK;
            self.state[phys].store(seq.wrapping_add(1), Ordering::Release);
            Self::fill_blank_row(&self.cells, phys, self.cols, ec);
            let final_seq = seq.wrapping_add(2) & SEQ_MASK;
            self.state[phys].store(final_seq, Ordering::Release);
            self.mark_row_dirty(phys);
        }

        std::sync::atomic::fence(Ordering::Release);
        if overwrite == 0 {
            self.len.fetch_add(n, Ordering::Release);
        } else {
            self.len.store(self.capacity, Ordering::Release);
            self.head
                .store((head + overwrite) % self.capacity, Ordering::Release);
        }
    }

    fn fill_blank_row(cells: &[UnsafeCell<Cell>], phys: usize, cols: usize, ec: Cell) {
        let start = phys * cols;
        unsafe {
            std::slice::from_raw_parts_mut(cells[start].get(), cols).fill(ec);
        }
    }

    pub fn is_wrapped(&self, logical: usize) -> bool {
        let head = self.head.load(Ordering::Relaxed);
        let phys = Self::phys(head, logical, self.capacity);
        self.state[phys].load(Ordering::Acquire) & WRAPPED_BIT != 0
    }

    fn advance_head(&self) -> (usize, usize, bool) {
        let len = self.len.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Relaxed);
        if len < self.capacity {
            let phys = (head + len) % self.capacity;
            (head, phys, true)
        } else {
            (head, head, false)
        }
    }

    fn write_row(&self, phys: usize, cells: &[Cell], wrapped: bool) {
        let seq = self.state[phys].load(Ordering::Relaxed) & SEQ_MASK;
        self.state[phys].store(seq.wrapping_add(1), Ordering::Release);
        let start = phys * self.cols;
        let copy = cells.len().min(self.cols);
        if copy > 0 {
            unsafe {
                ptr::copy_nonoverlapping(cells.as_ptr(), self.cells[start].get(), copy);
            }
        }
        if copy < self.cols {
            let rest = unsafe {
                std::slice::from_raw_parts_mut(self.cells[start + copy].get(), self.cols - copy)
            };
            rest.fill(Cell::BLANK);
        }
        let final_seq = seq.wrapping_add(2) & SEQ_MASK;
        let flag = if wrapped { WRAPPED_BIT } else { 0 };
        self.state[phys].store(final_seq | flag, Ordering::Release);
        self.mark_row_dirty(phys);
    }

    fn write_row_blank(&self, phys: usize, ec: Cell, wrapped: bool) {
        let seq = self.state[phys].load(Ordering::Relaxed) & SEQ_MASK;
        self.state[phys].store(seq.wrapping_add(1), Ordering::Release);
        let start = phys * self.cols;
        let row = unsafe { std::slice::from_raw_parts_mut(self.cells[start].get(), self.cols) };
        row.fill(ec);
        let final_seq = seq.wrapping_add(2) & SEQ_MASK;
        let flag = if wrapped { WRAPPED_BIT } else { 0 };
        self.state[phys].store(final_seq | flag, Ordering::Release);
        self.mark_row_dirty(phys);
    }

    /// Seqlock-protected read. Returns None if the writer holds the lock too long.
    pub fn read_row(&self, logical: usize) -> Option<RowView<'_>> {
        let len = self.len.load(Ordering::Acquire);
        if logical >= len {
            return None;
        }
        let head = self.head.load(Ordering::Acquire);
        let phys = Self::phys(head, logical, self.capacity);
        let mut yield_count = 0u32;
        loop {
            let mut spins = 0u32;
            loop {
                let s1 = self.state[phys].load(Ordering::Acquire);
                if s1 & 1 == 0 {
                    let start = phys * self.cols;
                    let cells =
                        unsafe { std::slice::from_raw_parts(self.cells[start].get(), self.cols) };
                    let s2 = self.state[phys].load(Ordering::Acquire);
                    if s2 == s1 {
                        return Some(RowView {
                            cells,
                            wrapped: s2 & WRAPPED_BIT != 0,
                            line_type: self.line_types[phys],
                        });
                    }
                }
                spins += 1;
                if spins >= READ_SPIN_LIMIT {
                    break;
                }
                std::hint::spin_loop();
            }
            yield_count += 1;
            if yield_count >= READ_YIELD_LIMIT {
                return None;
            }
            thread::yield_now();
        }
    }

    /// Writer-side read: returns the cells of a logical row without seqlock.
    ///
    /// # Safety
    ///
    /// The caller must ensure no concurrent `push_blank`, `push_row`, or
    /// `set_wrapped` is targeting this row.
    pub unsafe fn row_raw(&self, logical: usize) -> &[Cell] {
        let head = self.head.load(Ordering::Relaxed);
        let phys = Self::phys(head, logical, self.capacity);
        let start = phys * self.cols;
        unsafe { std::slice::from_raw_parts(self.cells[start].get(), self.cols) }
    }

    /// Writer-side write: returns a mutable slice of a logical row's cells.
    ///
    /// # Safety
    ///
    /// Only call from the single writer thread, on rows that are not
    /// mid-commit.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn row_raw_mut(&self, logical: usize) -> &mut [Cell] {
        let head = self.head.load(Ordering::Relaxed);
        let phys = Self::phys(head, logical, self.capacity);
        let start = phys * self.cols;
        unsafe { std::slice::from_raw_parts_mut(self.cells[start].get(), self.cols) }
    }

    /// Returns the line type for a logical row (writer-side, single-thread only).
    pub fn line_type(&self, logical: usize) -> u8 {
        let head = self.head.load(Ordering::Relaxed);
        let phys = Self::phys(head, logical, self.capacity);
        self.line_types[phys]
    }

    /// Sets the line type for a logical row (writer-side, single-thread only).
    ///
    /// # Safety
    ///
    /// Only call from the single writer thread. The GUI thread reads line_type
    /// via `RowView` which copies the value, so no data race occurs in practice.
    pub fn set_line_type(&self, logical: usize, line_type: u8) {
        let head = self.head.load(Ordering::Relaxed);
        let phys = Self::phys(head, logical, self.capacity);
        // SAFETY: Only called from the single writer thread. The GUI thread
        // reads line_type via RowView which copies the value atomically.
        unsafe {
            let ptr = self.line_types.as_ptr() as *mut u8;
            *ptr.add(phys) = line_type;
        }
    }

    /// Eager full-history reflow: rebuilds the entire scrollback at
    /// `new_cols` by replaying logical lines through the new width.
    ///
    /// Returns the new buffer. Logical lines are assembled from all
    /// rows sharing the same logical-start ancestor, then re-wrapped
    /// at the new width using bulk `copy_from_slice`.
    ///
    /// `cursor_cell_offset` returns the cursor's new position as
    /// (logical_line, cell_offset) after reflow, provided the cursor
    /// was anchored at `old_cursor_logical` + `old_cursor_offset`.
    pub fn reflow(
        &self,
        new_cols: usize,
        _erase_cell: Cell,
        old_cursor_row: usize,
        old_cursor_col: usize,
        old_viewport_top: usize,
    ) -> (Self, usize, usize, usize) {
        let old_len = self.len();
        let new_capacity = self.capacity;
        let new = Self::new(new_cols, new_capacity);

        if old_len == 0 {
            return (new, 0, 0, 0);
        }

        let mut old_row = 0usize;
        let mut new_cursor_row = 0usize;
        let mut new_cursor_col = 0usize;
        let mut new_viewport_top = 0usize;
        let mut buf: Vec<Cell> = Vec::new();
        let mut row_buf: Vec<Cell> = Vec::with_capacity(new_cols);

        while old_row < old_len {
            let start = old_row;
            let mut end = old_row + 1;
            while end < old_len && self.is_wrapped(end) {
                end += 1;
            }

            buf.clear();
            let total_cells = (end - start) * self.cols;
            buf.reserve(total_cells.saturating_sub(buf.len()));
            for r in start..end {
                let row = unsafe { self.row_raw(r) };
                buf.extend_from_slice(row);
            }

            strip_trailing_blanks(&mut buf);

            let first_new_row = rewrap_line(&buf, new_cols, &new, &mut row_buf);

            if old_row <= old_cursor_row && old_cursor_row < end {
                let cursor_offset_in_line = old_cursor_row - start;
                let cursor_cell_in_line = cursor_offset_in_line * self.cols + old_cursor_col;
                new_cursor_row = first_new_row + cursor_cell_in_line / new_cols;
                new_cursor_col = cursor_cell_in_line % new_cols;
            }

            if old_row <= old_viewport_top && old_viewport_top < end {
                let vp_offset_in_line = old_viewport_top - start;
                let vp_cell_in_line = vp_offset_in_line * self.cols;
                new_viewport_top = first_new_row + vp_cell_in_line / new_cols;
            }

            old_row = end;
        }

        (new, new_cursor_row, new_cursor_col, new_viewport_top)
    }

    /// Count of logical lines in the buffer.
    pub fn logical_line_count(&self) -> usize {
        let len = self.len();
        if len == 0 {
            return 0;
        }
        let mut count = 1;
        for i in 1..len {
            if self.is_logical_start(i) {
                count += 1;
            }
        }
        count
    }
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
    let slice: Vec<Cell> = row.drain(..cols).collect();
    new.push_row(slice.as_ref(), wrapped);
}

unsafe impl Send for ScrollbackBuffer {}
unsafe impl Sync for ScrollbackBuffer {}
