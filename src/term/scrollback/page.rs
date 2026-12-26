use std::{
    cell::UnsafeCell,
    sync::atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering},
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
    /// Logical-to-physical row slot mapping within this 64-row page.
    /// Rotating entries in `row_map` implements O(1) in-place scroll-region
    /// shifts with zero cell `memmove`.
    row_map: Box<[AtomicU8]>,
    /// High-water written column count per **physical** row slot (`0..=cols`).
    /// Every cell at `col >= written_cols[phys]` is guaranteed to be
    /// `Cell::BLANK`, allowing blanking and cross-page copies to touch only
    /// the actually written prefix instead of the entire row width.
    written_cols: Box<[AtomicU32]>,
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
        let mut row_map = Vec::with_capacity(PAGE_ROWS);
        let mut written_cols = Vec::with_capacity(PAGE_ROWS);
        let mut state = Vec::with_capacity(PAGE_ROWS);
        let mut dirty_cols = Vec::with_capacity(PAGE_ROWS);
        for r in 0..PAGE_ROWS {
            row_map.push(AtomicU8::new(r as u8));
            written_cols.push(AtomicU32::new(0));
            state.push(AtomicU16::new(0));
            dirty_cols.push(AtomicU32::new(DIRTY_COLS_CLEAN));
        }
        Self {
            cells: cells.into_boxed_slice(),
            row_map: row_map.into_boxed_slice(),
            written_cols: written_cols.into_boxed_slice(),
            state: state.into_boxed_slice(),
            rows: AtomicUsize::new(0),
            cols,
            dirty: AtomicU64::new(0),
            dirty_cols: dirty_cols.into_boxed_slice(),
        }
    }

    #[inline]
    fn phys_row(&self, row: usize) -> usize {
        self.row_map[row].load(Ordering::Relaxed) as usize
    }

    /// Blanks physical row slot `phys` with `ec`. When `ec == Cell::BLANK`,
    /// only the previously written prefix `0..written_cols[phys]` is filled.
    #[inline]
    fn blank_phys_slot(&self, phys: usize, ec: Cell) {
        let cols = self.cols;
        if cols == 0 {
            return;
        }
        let start = phys * cols;
        if ec == Cell::BLANK {
            let prev = (self.written_cols[phys].load(Ordering::Relaxed) as usize).min(cols);
            if prev > 0 {
                let slice =
                    unsafe { std::slice::from_raw_parts_mut(self.cells[start].get(), prev) };
                slice.fill(Cell::BLANK);
                self.written_cols[phys].store(0, Ordering::Relaxed);
            }
        } else {
            let slice = unsafe { std::slice::from_raw_parts_mut(self.cells[start].get(), cols) };
            slice.fill(ec);
            self.written_cols[phys].store(cols as u32, Ordering::Relaxed);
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

        let phys = self.phys_row(row);
        let start = phys * self.cols;
        let copy = cells.len().min(self.cols);
        if copy > 0 {
            unsafe {
                std::ptr::copy_nonoverlapping(cells.as_ptr(), self.cells[start].get(), copy);
            }
        }
        let prev_written =
            (self.written_cols[phys].load(Ordering::Relaxed) as usize).min(self.cols);
        if copy < prev_written {
            let rest = unsafe {
                std::slice::from_raw_parts_mut(self.cells[start + copy].get(), prev_written - copy)
            };
            rest.fill(Cell::BLANK);
        }
        self.written_cols[phys].store(copy as u32, Ordering::Relaxed);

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

        let phys = self.phys_row(row);
        self.blank_phys_slot(phys, ec);

        let final_seq = seq.wrapping_add(2) & SEQ_MASK;
        self.state[row].store(
            Self::pack_state(final_seq, line_type, wrapped),
            Ordering::Release,
        );
        self.mark_dirty_full(row);
    }

    #[inline]
    fn row_range_mask(top: usize, bottom: usize) -> u64 {
        let count = bottom - top + 1;
        if count >= PAGE_ROWS {
            u64::MAX
        } else {
            ((1u64 << count) - 1) << top
        }
    }

    /// Scrolls rows `[top..=bottom]` up by `count` lines in-place by rotating
    /// `row_map` (zero cell `memmove`!), blanking only the `count` recycled
    /// physical row slots with `ec`. Zero heap allocations.
    pub fn scroll_rows_up(&self, top: usize, bottom: usize, count: usize, ec: Cell) {
        let rc = self.row_count();
        if top > bottom || bottom >= rc || count == 0 {
            return;
        }
        let region_len = bottom - top + 1;
        let count = count.min(region_len);
        let shift = region_len - count;

        // Snapshot seqlocks, metadata, and row_map, then mark affected rows odd (writing).
        let mut seqs = [0u16; PAGE_ROWS];
        let mut meta = [(LINE_NORMAL, false); PAGE_ROWS];
        let mut map_snap = [0u8; PAGE_ROWS];
        for r in top..=bottom {
            let (seq, lt, wrapped) = Self::unpack_state(self.state[r].load(Ordering::Relaxed));
            seqs[r] = seq;
            meta[r] = (lt, wrapped);
            map_snap[r] = self.row_map[r].load(Ordering::Relaxed);
            self.state[r].store(seq.wrapping_add(1), Ordering::Relaxed);
        }
        std::sync::atomic::fence(Ordering::Release);

        // Rotate logical -> physical row mapping left by `count` (zero cell copies).
        for i in 0..shift {
            self.row_map[top + i].store(map_snap[top + i + count], Ordering::Relaxed);
        }
        // Recycle the `count` scrolled-off physical slots to the bottom and blank them.
        for i in 0..count {
            let recycled = map_snap[top + i];
            self.row_map[top + shift + i].store(recycled, Ordering::Relaxed);
            self.blank_phys_slot(recycled as usize, ec);
        }

        for i in 0..shift {
            let r = top + i;
            let (lt, wrapped) = meta[r + count];
            let final_seq = seqs[r].wrapping_add(2) & SEQ_MASK;
            self.state[r].store(Self::pack_state(final_seq, lt, wrapped), Ordering::Release);
            self.dirty_cols[r].store(DIRTY_COLS_FULL, Ordering::Release);
        }
        for r in (top + shift)..=bottom {
            let final_seq = seqs[r].wrapping_add(2) & SEQ_MASK;
            self.state[r].store(
                Self::pack_state(final_seq, LINE_NORMAL, false),
                Ordering::Release,
            );
            self.dirty_cols[r].store(DIRTY_COLS_FULL, Ordering::Release);
        }
        self.dirty
            .fetch_or(Self::row_range_mask(top, bottom), Ordering::Release);
    }

    /// Scrolls rows `[top..=bottom]` down by `count` lines in-place by rotating
    /// `row_map` (zero cell `memmove`!), blanking only the `count` recycled
    /// physical row slots with `ec`. Zero heap allocations.
    pub fn scroll_rows_down(&self, top: usize, bottom: usize, count: usize, ec: Cell) {
        let rc = self.row_count();
        if top > bottom || bottom >= rc || count == 0 {
            return;
        }
        let region_len = bottom - top + 1;
        let count = count.min(region_len);
        let shift = region_len - count;

        let mut seqs = [0u16; PAGE_ROWS];
        let mut meta = [(LINE_NORMAL, false); PAGE_ROWS];
        let mut map_snap = [0u8; PAGE_ROWS];
        for r in top..=bottom {
            let (seq, lt, wrapped) = Self::unpack_state(self.state[r].load(Ordering::Relaxed));
            seqs[r] = seq;
            meta[r] = (lt, wrapped);
            map_snap[r] = self.row_map[r].load(Ordering::Relaxed);
            self.state[r].store(seq.wrapping_add(1), Ordering::Relaxed);
        }
        std::sync::atomic::fence(Ordering::Release);

        // Recycle the `count` bottom physical slots to the top and blank them.
        for i in 0..count {
            let recycled = map_snap[top + shift + i];
            self.row_map[top + i].store(recycled, Ordering::Relaxed);
            self.blank_phys_slot(recycled as usize, ec);
        }
        // Shift surviving physical slots down in `row_map` (zero cell copies).
        for i in 0..shift {
            self.row_map[top + count + i].store(map_snap[top + i], Ordering::Relaxed);
        }

        for r in top..(top + count) {
            let final_seq = seqs[r].wrapping_add(2) & SEQ_MASK;
            self.state[r].store(
                Self::pack_state(final_seq, LINE_NORMAL, false),
                Ordering::Release,
            );
            self.dirty_cols[r].store(DIRTY_COLS_FULL, Ordering::Release);
        }
        for i in 0..shift {
            let r = top + count + i;
            let (lt, wrapped) = meta[top + i];
            let final_seq = seqs[r].wrapping_add(2) & SEQ_MASK;
            self.state[r].store(Self::pack_state(final_seq, lt, wrapped), Ordering::Release);
            self.dirty_cols[r].store(DIRTY_COLS_FULL, Ordering::Release);
        }
        self.dirty
            .fetch_or(Self::row_range_mask(top, bottom), Ordering::Release);
    }

    /// Copies a single row directly from `src_page[src_row]` into
    /// `self[dst_row]` with zero intermediate buffers (used when a scroll
    /// region spans a 64-row page boundary).
    pub fn copy_row_from(&self, dst_row: usize, src_page: &Page, src_row: usize) {
        if dst_row >= self.row_count() || src_row >= src_page.row_count() {
            return;
        }
        let (_, src_lt, src_wrapped) =
            Self::unpack_state(src_page.state[src_row].load(Ordering::Acquire));
        let (seq, _, _) = Self::unpack_state(self.state[dst_row].load(Ordering::Relaxed));
        self.state[dst_row].store(seq.wrapping_add(1), Ordering::Relaxed);
        std::sync::atomic::fence(Ordering::Release);

        let cols = self.cols.min(src_page.cols);
        if cols > 0 {
            let src_phys = src_page.phys_row(src_row);
            let dst_phys = self.phys_row(dst_row);
            let src_written =
                (src_page.written_cols[src_phys].load(Ordering::Relaxed) as usize).min(cols);
            let dst_written =
                (self.written_cols[dst_phys].load(Ordering::Relaxed) as usize).min(self.cols);
            if src_written > 0 {
                unsafe {
                    let src = src_page.cells[src_phys * src_page.cols].get() as *const Cell;
                    let dst = self.cells[dst_phys * self.cols].get();
                    if std::ptr::eq(self, src_page) {
                        std::ptr::copy(src, dst, src_written);
                    } else {
                        std::ptr::copy_nonoverlapping(src, dst, src_written);
                    }
                }
            }
            if dst_written > src_written {
                let rest = unsafe {
                    std::slice::from_raw_parts_mut(
                        self.cells[dst_phys * self.cols + src_written].get(),
                        dst_written - src_written,
                    )
                };
                rest.fill(Cell::BLANK);
            }
            self.written_cols[dst_phys].store(src_written as u32, Ordering::Relaxed);
        }

        let final_seq = seq.wrapping_add(2) & SEQ_MASK;
        self.state[dst_row].store(
            Self::pack_state(final_seq, src_lt, src_wrapped),
            Ordering::Release,
        );
        self.mark_dirty_full(dst_row);
    }

    /// Blanks rows `[top..=bottom]` in-place with a single seqlock fence and
    /// dirty-bit update.
    pub fn fill_rows_blank(&self, top: usize, bottom: usize, ec: Cell) {
        let rc = self.row_count();
        if top > bottom || bottom >= rc {
            return;
        }
        let mut seqs = [0u16; PAGE_ROWS];
        for r in top..=bottom {
            let (seq, _, _) = Self::unpack_state(self.state[r].load(Ordering::Relaxed));
            seqs[r] = seq;
            self.state[r].store(seq.wrapping_add(1), Ordering::Relaxed);
        }
        std::sync::atomic::fence(Ordering::Release);

        for r in top..=bottom {
            let phys = self.phys_row(r);
            self.blank_phys_slot(phys, ec);
        }

        for r in top..=bottom {
            let final_seq = seqs[r].wrapping_add(2) & SEQ_MASK;
            self.state[r].store(
                Self::pack_state(final_seq, LINE_NORMAL, false),
                Ordering::Release,
            );
            self.dirty_cols[r].store(DIRTY_COLS_FULL, Ordering::Release);
        }
        self.dirty
            .fetch_or(Self::row_range_mask(top, bottom), Ordering::Release);
    }

    pub fn read_row(&self, row: usize, out: &mut [Cell]) -> Option<(bool, u8)> {
        const SPIN_BEFORE_YIELD: usize = 256;
        const MAX_YIELDS: usize = 32;
        if row >= self.row_count() {
            return None;
        }
        let cols = self.cols;
        if out.len() < cols {
            return None;
        }
        let mut spins = 0;
        let mut yields = 0;
        loop {
            let s1 = self.state[row].load(Ordering::Acquire);
            if s1 & 1 == 0 {
                let phys = self.row_map[row].load(Ordering::Acquire) as usize;
                let start = phys * cols;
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
            if spins < SPIN_BEFORE_YIELD {
                std::hint::spin_loop();
            } else {
                if yields >= MAX_YIELDS {
                    return None;
                }
                spins = 0;
                yields += 1;
                std::thread::yield_now();
            }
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

        let phys = self.phys_row(row);
        let cells = unsafe {
            std::slice::from_raw_parts_mut(self.cells[phys * self.cols].get(), self.cols)
        };
        let result = f(cells);
        let new_end = dirty_end.min(self.cols) as u32;
        if new_end > self.written_cols[phys].load(Ordering::Relaxed) {
            self.written_cols[phys].store(new_end, Ordering::Relaxed);
        }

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
        self.state[row].store(Self::pack_state(new_seq, lt, wrapped), Ordering::Release);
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
        let old_cols = self.cols;
        self.rows.store(0, Ordering::Release);
        self.cols = cols;
        let n = PAGE_ROWS * cols;
        let reallocated = self.cells.len() < n;
        if reallocated {
            let mut cells = Vec::with_capacity(n);
            for _ in 0..n {
                cells.push(UnsafeCell::new(Cell::BLANK));
            }
            self.cells = cells.into_boxed_slice();
        }
        for row in 0..PAGE_ROWS {
            self.row_map[row].store(row as u8, Ordering::Release);
            if reallocated {
                self.written_cols[row].store(0, Ordering::Release);
            } else if cols != old_cols {
                self.written_cols[row].store(cols as u32, Ordering::Release);
            }
            self.state[row].store(0, Ordering::Release);
            self.dirty_cols[row].store(DIRTY_COLS_CLEAN, Ordering::Release);
        }
        self.dirty.store(0, Ordering::Release);
    }

    pub fn cells_for_row(&self, row: usize) -> Option<&[Cell]> {
        if row >= self.row_count() {
            return None;
        }
        let start = self.phys_row(row) * self.cols;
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
        let phys = self.phys_row(row);
        self.written_cols[phys].store(self.cols as u32, Ordering::Relaxed);
        let start = phys * self.cols;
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

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    use super::*;

    /// Stress-test concurrent PTY row writes + scroll-region rotations against
    /// lock-free `Page::read_row` snapshots: every `Some` read must be
    /// tear-free (uniform generation across the entire row) and all rows must
    /// read cleanly once the writer settles.
    #[test]
    fn concurrent_read_row_is_tear_free_and_converges() {
        let cols = 80;
        let rows = 24;
        let page = Arc::new(Page::new(cols));
        for _ in 0..rows {
            page.push_blank_raw(Cell::BLANK, false, LINE_NORMAL);
        }

        let done = Arc::new(AtomicBool::new(false));
        let writer_page = Arc::clone(&page);
        let writer_done = Arc::clone(&done);
        let writer = std::thread::spawn(move || {
            for iter in 0u32..4000 {
                let r = (iter as usize) % rows;
                let ch = char::from_u32(0x21 + (iter % 90)).unwrap();
                let cell = Cell {
                    ch,
                    fg: iter,
                    bg: iter.wrapping_mul(3),
                    flags: 0,
                    extra_index: 0,
                };
                writer_page.with_row_mut_range(r, 0, cols, |slice| {
                    slice.fill(cell);
                });
                if iter % 37 == 0 {
                    writer_page.scroll_rows_up(0, rows - 1, 1, Cell::BLANK);
                }
            }
            writer_done.store(true, Ordering::Release);
        });

        let mut buf = vec![Cell::BLANK; cols];
        let mut successful_reads = 0usize;
        while !done.load(Ordering::Acquire) {
            for r in 0..rows {
                if page.read_row(r, &mut buf).is_some() {
                    successful_reads += 1;
                    // Every cell in a snapshot row must come from the exact same write.
                    let first = buf[0];
                    for (c, &cell) in buf.iter().enumerate() {
                        assert_eq!(
                            cell, first,
                            "torn read detected at row {r} col {c}: {cell:?} != {first:?}"
                        );
                    }
                }
            }
        }

        writer.join().unwrap();
        assert!(
            successful_reads > 0,
            "reader should observe concurrent rows"
        );

        // Once writes stop, every single row must snapshot cleanly with zero None.
        for r in 0..rows {
            assert!(
                page.read_row(r, &mut buf).is_some(),
                "row {r} must read cleanly once writer settles"
            );
            let first = buf[0];
            assert!(buf.iter().all(|&c| c == first));
        }
    }
}
