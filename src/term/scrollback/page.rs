use std::{
    cell::UnsafeCell,
    sync::atomic::{AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering},
};

use crate::term::scrollback::Cell;

const SEQ_MASK: u16 = 0x1fff;
const WRAPPED_BIT: u16 = 0x8000;
const LINE_TYPE_MASK: u16 = 0x6000;
const LINE_TYPE_SHIFT: u16 = 13;

/// Packed `(min_col: u16, max_col_exclusive: u16)` sentinel meaning "no dirty cells".
const DIRTY_COLS_CLEAN: u32 = (u16::MAX as u32) << 16;
/// Packed sentinel meaning "entire row dirty".
const DIRTY_COLS_FULL: u32 = u16::MAX as u32;

pub const PAGE_ROWS: usize = 64;

pub const LINE_NORMAL: u8 = 0;
pub const LINE_DWL: u8 = 1;
pub const LINE_DHL_TOP: u8 = 2;
pub const LINE_DHL_BOTTOM: u8 = 3;

pub struct Page {
    cells: Box<[UnsafeCell<Cell>]>,
    state: Box<[AtomicU16]>,
    rows: AtomicUsize,
    pub cols: usize,
    pub dirty: AtomicU64,
    /// Per-row dirty column range packed as `(min_col << 16) | max_col_exclusive`.
    dirty_cols: Box<[AtomicU32]>,
}

impl Page {
    pub fn new(cols: usize) -> Self {
        let n = PAGE_ROWS * cols;
        let mut cells = Vec::with_capacity(n);
        for _ in 0..n {
            cells.push(UnsafeCell::new(Cell::BLANK));
        }
        let mut state = Vec::with_capacity(PAGE_ROWS);
        let mut dirty_cols = Vec::with_capacity(PAGE_ROWS);
        for _ in 0..PAGE_ROWS {
            state.push(AtomicU16::new(0));
            dirty_cols.push(AtomicU32::new(DIRTY_COLS_CLEAN));
        }
        Self {
            cells: cells.into_boxed_slice(),
            state: state.into_boxed_slice(),
            rows: AtomicUsize::new(0),
            cols,
            dirty: AtomicU64::new(0),
            dirty_cols: dirty_cols.into_boxed_slice(),
        }
    }

    #[inline]
    pub fn mark_dirty_full(&self, row: usize) {
        if row < PAGE_ROWS {
            self.dirty_cols[row].store(DIRTY_COLS_FULL, Ordering::Release);
            self.dirty.fetch_or(1u64 << row, Ordering::Release);
        }
    }

    #[inline]
    pub fn mark_dirty_cols(&self, row: usize, start_col: usize, end_col: usize) {
        if row >= PAGE_ROWS || start_col >= end_col {
            return;
        }
        let s = start_col.min(u16::MAX as usize) as u16;
        let e = end_col.min(u16::MAX as usize) as u16;
        let _ = self.dirty_cols[row].try_update(Ordering::AcqRel, Ordering::Acquire, |old| {
            let old_min = (old >> 16) as u16;
            let old_max = (old & 0xffff) as u16;
            let new_min = old_min.min(s);
            let new_max = old_max.max(e);
            let packed = ((new_min as u32) << 16) | (new_max as u32);
            Some(packed)
        });
        self.dirty.fetch_or(1u64 << row, Ordering::Release);
    }

    pub fn row_count(&self) -> usize {
        self.rows.load(Ordering::Acquire)
    }

    pub fn is_full(&self) -> bool {
        self.row_count() >= PAGE_ROWS
    }

    fn pack_state(seq: u16, line_type: u8, wrapped: bool) -> u16 {
        let base = seq & SEQ_MASK;
        let lt = (line_type as u16) << LINE_TYPE_SHIFT;
        let w = if wrapped { WRAPPED_BIT } else { 0 };
        base | lt | w
    }

    fn unpack_state(s: u16) -> (u16, u8, bool) {
        let seq = s & SEQ_MASK;
        let line_type = ((s & LINE_TYPE_MASK) >> LINE_TYPE_SHIFT) as u8;
        let wrapped = s & WRAPPED_BIT != 0;
        (seq, line_type, wrapped)
    }

    pub fn push_row_raw(&self, cells: &[Cell], wrapped: bool, line_type: u8) {
        let phys = self.row_count();
        if phys >= PAGE_ROWS {
            return;
        }
        self.write_row(phys, cells, wrapped, line_type);
        self.rows.fetch_add(1, Ordering::Release);
    }

    pub fn push_blank_raw(&self, ec: Cell, wrapped: bool, line_type: u8) {
        let phys = self.row_count();
        if phys >= PAGE_ROWS {
            return;
        }
        self.write_row_blank(phys, ec, wrapped, line_type);
        self.rows.fetch_add(1, Ordering::Release);
    }

    pub fn write_row(&self, row: usize, cells: &[Cell], wrapped: bool, line_type: u8) {
        let (seq, _, _) = Self::unpack_state(self.state[row].load(Ordering::Relaxed));
        self.state[row].store(seq.wrapping_add(1), Ordering::Relaxed);
        std::sync::atomic::fence(Ordering::Release);

        let start = row * self.cols;
        let copy = cells.len().min(self.cols);
        if copy > 0 {
            unsafe {
                std::ptr::copy_nonoverlapping(cells.as_ptr(), self.cells[start].get(), copy);
            }
        }
        if copy < self.cols {
            let rest = unsafe {
                std::slice::from_raw_parts_mut(self.cells[start + copy].get(), self.cols - copy)
            };
            rest.fill(Cell::BLANK);
        }

        let final_seq = seq.wrapping_add(2) & SEQ_MASK;
        self.state[row].store(
            Self::pack_state(final_seq, line_type, wrapped),
            Ordering::Release,
        );
        self.mark_dirty_full(row);
    }

    fn write_row_blank(&self, row: usize, ec: Cell, wrapped: bool, line_type: u8) {
        let (seq, _, _) = Self::unpack_state(self.state[row].load(Ordering::Relaxed));
        self.state[row].store(seq.wrapping_add(1), Ordering::Relaxed);
        std::sync::atomic::fence(Ordering::Release);

        let start = row * self.cols;
        let slice = unsafe { std::slice::from_raw_parts_mut(self.cells[start].get(), self.cols) };
        slice.fill(ec);

        let final_seq = seq.wrapping_add(2) & SEQ_MASK;
        self.state[row].store(
            Self::pack_state(final_seq, line_type, wrapped),
            Ordering::Release,
        );
        self.mark_dirty_full(row);
    }

    pub fn read_row(&self, row: usize, out: &mut [Cell]) -> Option<(bool, u8)> {
        const SPIN_LIMIT: usize = 100;
        if row >= self.row_count() {
            return None;
        }
        let cols = self.cols;
        if out.len() < cols {
            return None;
        }
        let start = row * cols;
        let mut spins = 0;
        loop {
            let s1 = self.state[row].load(Ordering::Acquire);
            if s1 & 1 == 0 {
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        self.cells[start].get() as *const Cell,
                        out.as_mut_ptr(),
                        cols,
                    );
                }
                std::sync::atomic::fence(Ordering::Acquire);
                let s2 = self.state[row].load(Ordering::Acquire);
                if s2 == s1 {
                    let (_, lt, wrapped) = Self::unpack_state(s2);
                    return Some((wrapped, lt));
                }
            }
            spins += 1;
            if spins >= SPIN_LIMIT {
                return None;
            }
            std::hint::spin_loop();
        }
    }

    pub fn with_row<F, R>(&self, row: usize, f: &mut F) -> Option<R>
    where
        F: FnMut(&[Cell]) -> R,
    {
        if row >= self.row_count() {
            return None;
        }
        let cols = self.cols;
        if cols <= 256 {
            let mut stack_buf = [Cell::BLANK; 256];
            self.read_row(row, &mut stack_buf[..cols])?;
            Some(f(&stack_buf[..cols]))
        } else {
            let mut heap_buf = vec![Cell::BLANK; cols];
            self.read_row(row, &mut heap_buf)?;
            Some(f(&heap_buf))
        }
    }

    pub fn with_row_mut<F, R>(&self, row: usize, f: F) -> Option<R>
    where
        F: FnOnce(&mut [Cell]) -> R,
    {
        self.with_row_mut_range(row, 0, self.cols, f)
    }

    pub fn with_row_mut_range<F, R>(
        &self,
        row: usize,
        dirty_start: usize,
        dirty_end: usize,
        f: F,
    ) -> Option<R>
    where
        F: FnOnce(&mut [Cell]) -> R,
    {
        if row >= self.row_count() {
            return None;
        }
        let (seq, line_type, wrapped) = Self::unpack_state(self.state[row].load(Ordering::Relaxed));
        self.state[row].store(seq.wrapping_add(1), Ordering::Relaxed);
        std::sync::atomic::fence(Ordering::Release);

        let cells =
            unsafe { std::slice::from_raw_parts_mut(self.cells[row * self.cols].get(), self.cols) };
        let result = f(cells);

        let final_seq = seq.wrapping_add(2) & SEQ_MASK;
        self.state[row].store(
            Self::pack_state(final_seq, line_type, wrapped),
            Ordering::Release,
        );
        if dirty_start == 0 && dirty_end >= self.cols {
            self.mark_dirty_full(row);
        } else {
            self.mark_dirty_cols(row, dirty_start, dirty_end);
        }
        Some(result)
    }

    pub fn is_wrapped(&self, row: usize) -> bool {
        if row >= self.row_count() {
            return false;
        }
        self.state[row].load(Ordering::Acquire) & WRAPPED_BIT != 0
    }

    pub fn set_wrapped(&self, row: usize, wrapped: bool) {
        if row >= self.row_count() {
            return;
        }
        let old = self.state[row].load(Ordering::Relaxed);
        let (seq, lt, old_wrapped) = Self::unpack_state(old);
        if old_wrapped == wrapped {
            return;
        }
        // Bump the seqlock version so a concurrent read_row cannot accept a
        // torn mix of old cells + new wrap flag (s1 != s2 forces retry).
        let new_seq = seq.wrapping_add(2) & SEQ_MASK;
        self.state[row].store(
            Self::pack_state(new_seq, lt, wrapped),
            Ordering::Release,
        );
        self.mark_dirty_full(row);
    }

    pub fn line_type(&self, row: usize) -> u8 {
        if row >= self.row_count() {
            return LINE_NORMAL;
        }
        let (_, lt, _) = Self::unpack_state(self.state[row].load(Ordering::Acquire));
        lt
    }

    pub fn set_line_type(&self, row: usize, line_type: u8) {
        if row >= self.row_count() {
            return;
        }
        let old = self.state[row].load(Ordering::Relaxed);
        let (seq, old_lt, wrapped) = Self::unpack_state(old);
        if old_lt == line_type {
            return;
        }
        let new_seq = seq.wrapping_add(2) & SEQ_MASK;
        self.state[row].store(
            Self::pack_state(new_seq, line_type, wrapped),
            Ordering::Release,
        );
        self.mark_dirty_full(row);
    }

    pub fn clear(&mut self, cols: usize) {
        self.rows.store(0, Ordering::Release);
        self.cols = cols;
        let n = PAGE_ROWS * cols;
        if self.cells.len() < n {
            let mut cells = Vec::with_capacity(n);
            for _ in 0..n {
                cells.push(UnsafeCell::new(Cell::BLANK));
            }
            self.cells = cells.into_boxed_slice();
        }
        for row in 0..PAGE_ROWS {
            self.state[row].store(0, Ordering::Release);
            self.dirty_cols[row].store(DIRTY_COLS_CLEAN, Ordering::Release);
        }
        self.dirty.store(0, Ordering::Release);
    }

    pub fn cells_for_row(&self, row: usize) -> Option<&[Cell]> {
        if row >= self.row_count() {
            return None;
        }
        let start = row * self.cols;
        unsafe {
            Some(std::slice::from_raw_parts(
                self.cells[start].get() as *const Cell,
                self.cols,
            ))
        }
    }

    #[allow(clippy::mut_from_ref)]
    pub fn cells_for_row_mut(&self, row: usize) -> Option<&mut [Cell]> {
        if row >= self.row_count() {
            return None;
        }
        let start = row * self.cols;
        unsafe {
            Some(std::slice::from_raw_parts_mut(
                self.cells[start].get(),
                self.cols,
            ))
        }
    }

    pub fn is_reset(&self, row: usize) -> bool {
        if row >= self.row_count() {
            return true;
        }
        self.state[row].load(Ordering::Acquire) & SEQ_MASK == 0
    }

    pub fn flush_dirty_bits(&self, phys_start: usize, phys_end: usize) -> u64 {
        let mask = if phys_start == 0 && phys_end >= PAGE_ROWS {
            u64::MAX
        } else if phys_start >= PAGE_ROWS || phys_start >= phys_end {
            0
        } else if phys_end >= PAGE_ROWS {
            !((1u64 << phys_start) - 1)
        } else {
            ((1u64 << phys_end) - 1) & !((1u64 << phys_start) - 1)
        };
        if mask == 0 {
            return 0;
        }
        // Fast-path Shared-state load avoids atomic RMW cache-line ping-pong
        // with the PTY worker thread on clean frames.
        if self.dirty.load(Ordering::Acquire) & mask == 0 {
            return 0;
        }
        let bits = self.dirty.fetch_and(!mask, Ordering::AcqRel) & mask;
        let mut rem = bits;
        while rem != 0 {
            let row = rem.trailing_zeros() as usize;
            rem &= rem - 1;
            self.dirty_cols[row].store(DIRTY_COLS_CLEAN, Ordering::Release);
        }
        bits
    }

    /// Atomically read and clear dirty bits and per-row column spans in
    /// `[phys_start, phys_end)`, appending `(logical_row, col_start, col_end)`.
    pub fn flush_dirty_with_cols(
        &self,
        phys_start: usize,
        phys_end: usize,
        page_abs_start: usize,
        first_row: usize,
        out: &mut Vec<(usize, usize, usize)>,
    ) {
        let mask = if phys_start == 0 && phys_end >= PAGE_ROWS {
            u64::MAX
        } else if phys_start >= PAGE_ROWS || phys_start >= phys_end {
            0
        } else if phys_end >= PAGE_ROWS {
            !((1u64 << phys_start) - 1)
        } else {
            ((1u64 << phys_end) - 1) & !((1u64 << phys_start) - 1)
        };
        if mask == 0 {
            return;
        }
        // Fast-path Shared-state load avoids atomic RMW cache-line ping-pong
        // with the PTY worker thread on clean frames.
        if self.dirty.load(Ordering::Acquire) & mask == 0 {
            return;
        }
        let mut bits = self.dirty.fetch_and(!mask, Ordering::AcqRel) & mask;
        while bits != 0 {
            let row = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            let packed = self.dirty_cols[row].swap(DIRTY_COLS_CLEAN, Ordering::AcqRel);
            let min_col = (packed >> 16) as usize;
            let max_col = (packed & 0xffff) as usize;
            let (c_start, c_end) = if min_col < max_col {
                (min_col.min(self.cols), max_col.min(self.cols))
            } else {
                // Concurrent write raced between fetch_and and swap: fall back to full row.
                (0, self.cols)
            };
            let logical = (page_abs_start + row).saturating_sub(first_row);
            out.push((logical, c_start, c_end));
        }
    }
}

// SAFETY: Page uses UnsafeCell for interior mutability but all
// read/write access is synchronised through atomic seq numbers,
// making it safe to share across threads.
unsafe impl Send for Page {}
unsafe impl Sync for Page {}
