use std::{
    cell::UnsafeCell,
    mem, ptr,
    sync::atomic::{AtomicU16, AtomicUsize, Ordering},
};

use crate::term::cell::Cell;

const SEQ_MASK: u16 = 0x1fff;
const WRAPPED_BIT: u16 = 0x8000;

/// Lock-free SPSC flat ring buffer storing terminal line history.
///
/// All cells live in a single contiguous allocation. A row-level seqlock
/// (sequence counter packed with the soft-wrap flag in [`AtomicU16`])
/// ensures safe concurrent access between the single writer (PTY worker)
/// and any number of readers (GUI thread).
///
/// # Writer protocol
///
/// 1. Bump sequence (odd = writer active).
/// 2. Copy cells / fill blanks.
/// 3. Bump sequence again (even = done), set wrapped flag.
/// 4. Increment `len` with [`Ordering::Release`].
///
/// # Reader protocol ([`read_row`])
///
/// 1. Snapshot `len` and `head` ([`Ordering::Acquire`]).
/// 2. Read per-row `state` — if odd, spin.
/// 3. Read cells.
/// 4. Re-read `state` — if changed, retry.
pub struct ScrollbackBuffer {
    cells: Box<[UnsafeCell<Cell>]>,
    /// Bits 0..12 = sequence counter, bit 15 = soft-wrap flag.
    state: Box<[AtomicU16]>,
    head: AtomicUsize,
    len: AtomicUsize,
    capacity: usize,
    cols: usize,
}

/// A borrowed view of one row of cells together with its soft-wrap flag.
pub struct RowView<'a> {
    pub cells: &'a [Cell],
    pub wrapped: bool,
}

impl ScrollbackBuffer {
    /// Creates a new buffer.
    ///
    /// `capacity` is the maximum number of rows. Compute it from the
    /// configured scrollback size in bytes:
    ///
    /// ```ignore
    /// let row_bytes = cols * size_of::<Cell>() + size_of::<AtomicU16>();
    /// let capacity = (scrollback_size_bytes / row_bytes).max(rows);
    /// ```
    pub fn new(cols: usize, capacity: usize) -> Self {
        let n = capacity * cols;
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            v.push(UnsafeCell::new(Cell::BLANK));
        }
        let mut s = Vec::with_capacity(capacity);
        for _ in 0..capacity {
            s.push(AtomicU16::new(0));
        }
        Self {
            cells: v.into_boxed_slice(),
            state: s.into_boxed_slice(),
            head: AtomicUsize::new(0),
            len: AtomicUsize::new(0),
            capacity,
            cols,
        }
    }

    /// Returns the per-row memory overhead in bytes (useful for capacity
    /// planning).
    #[inline]
    pub fn row_bytes(cols: usize) -> usize {
        cols * mem::size_of::<Cell>() + mem::size_of::<AtomicU16>()
    }

    /// Number of valid rows currently in the buffer.
    #[inline]
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.len.load(Ordering::Acquire)
    }

    /// Column count (fixed at creation time; a resize requires a new buffer
    /// or a reflow).
    #[inline]
    pub fn cols(&self) -> usize {
        self.cols
    }

    /// Maximum number of rows the buffer can hold before wrapping.
    #[inline]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn clear_history(&self) {
        self.head.store(0, Ordering::Release);
        self.len.store(0, Ordering::Release);
    }

    /// Physical index for logical row, given a snapshot of head.
    #[inline]
    fn phys(head: usize, logical: usize, capacity: usize) -> usize {
        (head + logical) % capacity
    }

    // ── Writer API (single writer, PTY worker thread) ──

    /// Appends a blank row and returns its logical index.
    pub fn push_blank(&self) -> usize {
        let (head, phys, is_new) = self.advance_head();
        self.write_row_blank(phys);
        std::sync::atomic::fence(Ordering::Release);
        if is_new {
            self.len.fetch_add(1, Ordering::Release)
        } else {
            self.head.store(head.wrapping_add(1), Ordering::Release);
            self.capacity - 1
        }
    }

    /// Appends `cells` (truncated / blank-padded to `self.cols`) and
    /// returns the new row's logical index.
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

    /// Sets the soft-wrap flag on an existing logical row.
    ///
    /// Uses atomic CAS to update only the wrapped bit while preserving
    /// the sequence counter, ensuring lock-free operation.
    pub fn set_wrapped(&self, logical: usize, wrapped: bool) {
        let head = self.head.load(Ordering::Relaxed);
        let phys = Self::phys(head, logical, self.capacity);
        let new_wrapped = if wrapped { WRAPPED_BIT } else { 0 };

        let mut old = self.state[phys].load(Ordering::Relaxed);
        loop {
            let mut new = old & SEQ_MASK;
            new |= new_wrapped;

            match self.state[phys].compare_exchange_weak(
                old,
                new,
                Ordering::Release,
                Ordering::Relaxed,
            ) {
                Ok(_) => return,
                Err(actual) => old = actual,
            }
        }
    }

    /// Appends `n` blank rows in a single batch.
    ///
    /// All rows are filled and the metadata (`len` / `head`) is updated
    /// atomically once at the end, so readers observe either 0 or N new
    /// rows — never a partial batch.
    pub fn push_blanks(&self, n: usize) {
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
            self.state[phys].store(seq.wrapping_add(1), Ordering::Relaxed);
            Self::fill_blank_row(&self.cells, phys, self.cols);
            let final_seq = seq.wrapping_add(2) & SEQ_MASK;
            self.state[phys].store(final_seq, Ordering::Release);
        }

        for i in 0..overwrite {
            let phys = (head + i) % self.capacity;
            let seq = self.state[phys].load(Ordering::Relaxed) & SEQ_MASK;
            self.state[phys].store(seq.wrapping_add(1), Ordering::Relaxed);
            Self::fill_blank_row(&self.cells, phys, self.cols);
            let final_seq = seq.wrapping_add(2) & SEQ_MASK;
            self.state[phys].store(final_seq, Ordering::Release);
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

    #[inline(always)]
    fn fill_blank_row(cells: &[UnsafeCell<Cell>], phys: usize, cols: usize) {
        let start = phys * cols;
        unsafe {
            std::slice::from_raw_parts_mut(cells[start].get(), cols).fill(Cell::BLANK);
        }
    }

    /// Returns the wrapped flag for a logical row (writer-side, one-shot
    /// snapshot — no seqlock retry in the fast path).
    #[inline]
    pub fn is_wrapped(&self, logical: usize) -> bool {
        let head = self.head.load(Ordering::Relaxed);
        let phys = Self::phys(head, logical, self.capacity);
        self.state[phys].load(Ordering::Acquire) & WRAPPED_BIT != 0
    }

    // ── Writer internal helpers ──

    /// Returns `(current_head, physical_slot_to_write, is_new_row)`.
    /// `is_new_row` is `true` when there is space for a fresh row;
    /// `false` means the buffer is at capacity and the oldest row slot
    /// is reused.
    #[inline]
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
    }

    fn write_row_blank(&self, phys: usize) {
        let seq = self.state[phys].load(Ordering::Relaxed) & SEQ_MASK;
        self.state[phys].store(seq.wrapping_add(1), Ordering::Release);
        let start = phys * self.cols;
        let row = unsafe { std::slice::from_raw_parts_mut(self.cells[start].get(), self.cols) };
        row.fill(Cell::BLANK);
        let final_seq = seq.wrapping_add(2) & SEQ_MASK;
        self.state[phys].store(final_seq, Ordering::Release);
    }

    // ── Reader API (GUI thread) ──

    /// Returns a consistent snapshot of logical row with seqlock
    /// protection. Returns [`None`] if the row index is out of range.
    pub fn read_row(&self, logical: usize) -> Option<RowView<'_>> {
        let len = self.len.load(Ordering::Acquire);
        if logical >= len {
            return None;
        }
        let head = self.head.load(Ordering::Acquire);
        let phys = Self::phys(head, logical, self.capacity);
        loop {
            let s1 = self.state[phys].load(Ordering::Acquire);
            if s1 & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            let start = phys * self.cols;
            let cells = unsafe { std::slice::from_raw_parts(self.cells[start].get(), self.cols) };
            let s2 = self.state[phys].load(Ordering::Acquire);
            if s2 != s1 {
                continue;
            }
            return Some(RowView {
                cells,
                wrapped: s2 & WRAPPED_BIT != 0,
            });
        }
    }

    /// Reads a row without the seqlock.
    ///
    /// Only safe when called by the single writer thread on a row that
    /// is not concurrently being committed by [`push_blank`], [`push_row`]
    /// or [`set_wrapped`].
    ///
    /// # Safety
    ///
    /// The caller must ensure no concurrent `push_*` / `set_wrapped` is
    /// targeting this row.
    #[inline]
    pub unsafe fn row_raw(&self, logical: usize) -> &[Cell] {
        let head = self.head.load(Ordering::Relaxed);
        let phys = Self::phys(head, logical, self.capacity);
        let start = phys * self.cols;
        unsafe { std::slice::from_raw_parts(self.cells[start].get(), self.cols) }
    }

    /// Mutable access to a row's cells — writer-side only, no seqlock.
    ///
    /// The caller is responsible for bumping seqlock afterwards
    /// (via [`set_wrapped`] or [`push_row`]) if the change must be
    /// visible to readers.
    ///
    /// # Safety
    ///
    /// Only call from the single writer thread, on rows that are not
    /// mid-commit.
    #[inline]
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn row_raw_mut(&self, logical: usize) -> &mut [Cell] {
        let head = self.head.load(Ordering::Relaxed);
        let phys = Self::phys(head, logical, self.capacity);
        let start = phys * self.cols;
        unsafe { std::slice::from_raw_parts_mut(self.cells[start].get(), self.cols) }
    }
}

// SAFETY: All mutation goes through UnsafeCell + atomic coordination.
// The seqlock protocol prevents data races.
unsafe impl Send for ScrollbackBuffer {}
unsafe impl Sync for ScrollbackBuffer {}
