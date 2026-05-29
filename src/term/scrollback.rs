use std::{
    cell::UnsafeCell,
    mem, ptr,
    sync::atomic::{AtomicU16, AtomicUsize, Ordering},
    thread,
};

use crate::term::cell::Cell;

const SEQ_MASK: u16 = 0x1fff;
const WRAPPED_BIT: u16 = 0x8000;
const READ_SPIN_LIMIT: u32 = 1024;
const READ_YIELD_LIMIT: u32 = 4;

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
    pub fn row_bytes(cols: usize) -> usize {
        cols * mem::size_of::<Cell>() + mem::size_of::<AtomicU16>()
    }

    /// Number of valid rows currently in the buffer.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.len.load(Ordering::Acquire)
    }

    /// Column count (fixed at creation time; a resize requires a new buffer
    /// or a reflow).
    pub fn cols(&self) -> usize {
        self.cols
    }

    /// Maximum number of rows the buffer can hold before wrapping.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn clear_history(&self) {
        self.head.store(0, Ordering::Release);
        self.len.store(0, Ordering::Release);
    }

    /// Physical index for logical row, given a snapshot of head.
    fn phys(head: usize, logical: usize, capacity: usize) -> usize {
        (head + logical) % capacity
    }

    /// Appends a blank row and returns its logical index.
    pub fn push_blank(&self, ec: Cell) -> usize {
        let (head, phys, is_new) = self.advance_head();
        self.write_row_blank(phys, ec);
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
    /// SPSC writer-only — no CAS needed since no other thread can touch
    /// this row's state while the writer holds it.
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

    /// Appends `n` blank rows in a single batch.
    ///
    /// All rows are filled and the metadata (`len` / `head`) is updated
    /// atomically once at the end, so readers observe either 0 or N new
    /// rows — never a partial batch.
    ///
    /// `n` is clamped to `capacity` to prevent wrap overflow from
    /// pathological inputs.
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
            self.state[phys].store(seq.wrapping_add(1), Ordering::Relaxed);
            Self::fill_blank_row(&self.cells, phys, self.cols, ec);
            let final_seq = seq.wrapping_add(2) & SEQ_MASK;
            self.state[phys].store(final_seq, Ordering::Release);
        }

        for i in 0..overwrite {
            let phys = (head + i) % self.capacity;
            let seq = self.state[phys].load(Ordering::Relaxed) & SEQ_MASK;
            self.state[phys].store(seq.wrapping_add(1), Ordering::Relaxed);
            Self::fill_blank_row(&self.cells, phys, self.cols, ec);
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

    fn fill_blank_row(cells: &[UnsafeCell<Cell>], phys: usize, cols: usize, ec: Cell) {
        let start = phys * cols;
        unsafe {
            std::slice::from_raw_parts_mut(cells[start].get(), cols).fill(ec);
        }
    }

    /// Returns the wrapped flag for a logical row (writer-side, one-shot
    /// snapshot — no seqlock retry in the fast path).
    pub fn is_wrapped(&self, logical: usize) -> bool {
        let head = self.head.load(Ordering::Relaxed);
        let phys = Self::phys(head, logical, self.capacity);
        self.state[phys].load(Ordering::Acquire) & WRAPPED_BIT != 0
    }

    /// Returns `(current_head, physical_slot_to_write, is_new_row)`.
    /// `is_new_row` is `true` when there is space for a fresh row;
    /// `false` means the buffer is at capacity and the oldest row slot
    /// is reused.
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

    fn write_row_blank(&self, phys: usize, ec: Cell) {
        let seq = self.state[phys].load(Ordering::Relaxed) & SEQ_MASK;
        self.state[phys].store(seq.wrapping_add(1), Ordering::Release);
        let start = phys * self.cols;
        let row = unsafe { std::slice::from_raw_parts_mut(self.cells[start].get(), self.cols) };
        row.fill(ec);
        let final_seq = seq.wrapping_add(2) & SEQ_MASK;
        self.state[phys].store(final_seq, Ordering::Release);
    }

    /// Returns a consistent snapshot of logical row with seqlock
    /// protection. Returns [`None`] if the row index is out of range.
    ///
    /// Uses bounded spin (1024 iterations) then yields the thread up to 4
    /// times. If the writer is still mid-commit after yielding, returns
    /// [`None`] instead of spinning indefinitely — preventing priority
    /// inversion on preemptive kernels.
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
