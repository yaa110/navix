use std::{
    cell::UnsafeCell,
    sync::atomic::{AtomicU16, AtomicU64, AtomicUsize, Ordering},
};

use crate::term::scrollback::Cell;

const SEQ_MASK: u16 = 0x1fff;
const WRAPPED_BIT: u16 = 0x8000;
const LINE_TYPE_MASK: u16 = 0x6000;
const LINE_TYPE_SHIFT: u16 = 13;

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
}

impl Page {
    pub fn new(cols: usize) -> Self {
        let n = PAGE_ROWS * cols;
        let mut cells = Vec::with_capacity(n);
        for _ in 0..n {
            cells.push(UnsafeCell::new(Cell::BLANK));
        }
        let mut state = Vec::with_capacity(PAGE_ROWS);
        for _ in 0..PAGE_ROWS {
            state.push(AtomicU16::new(0));
        }
        Self {
            cells: cells.into_boxed_slice(),
            state: state.into_boxed_slice(),
            rows: AtomicUsize::new(0),
            cols,
            dirty: AtomicU64::new(0),
        }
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
        self.state[row].store(seq.wrapping_add(1), Ordering::Release);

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
        self.dirty.fetch_or(1u64 << row, Ordering::Release);
    }

    fn write_row_blank(&self, row: usize, ec: Cell, wrapped: bool, line_type: u8) {
        let (seq, _, _) = Self::unpack_state(self.state[row].load(Ordering::Relaxed));
        self.state[row].store(seq.wrapping_add(1), Ordering::Release);

        let start = row * self.cols;
        let slice = unsafe { std::slice::from_raw_parts_mut(self.cells[start].get(), self.cols) };
        slice.fill(ec);

        let final_seq = seq.wrapping_add(2) & SEQ_MASK;
        self.state[row].store(
            Self::pack_state(final_seq, line_type, wrapped),
            Ordering::Release,
        );
        self.dirty.fetch_or(1u64 << row, Ordering::Release);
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
        const SPIN_LIMIT: usize = 100;
        if row >= self.row_count() {
            return None;
        }
        let mut spins = 0;
        loop {
            let s1 = self.state[row].load(Ordering::Acquire);
            if s1 & 1 == 0 {
                let cells = unsafe {
                    std::slice::from_raw_parts(
                        self.cells[row * self.cols].get() as *const Cell,
                        self.cols,
                    )
                };
                let result = f(cells);
                let s2 = self.state[row].load(Ordering::Acquire);
                if s2 == s1 {
                    return Some(result);
                }
            }
            spins += 1;
            if spins >= SPIN_LIMIT {
                return None;
            }
            std::hint::spin_loop();
        }
    }

    pub fn with_row_mut<F, R>(&self, row: usize, f: F) -> Option<R>
    where
        F: FnOnce(&mut [Cell]) -> R,
    {
        if row >= self.row_count() {
            return None;
        }
        let (seq, line_type, wrapped) = Self::unpack_state(self.state[row].load(Ordering::Relaxed));
        self.state[row].store(seq.wrapping_add(1), Ordering::Release);

        let cells =
            unsafe { std::slice::from_raw_parts_mut(self.cells[row * self.cols].get(), self.cols) };
        let result = f(cells);

        let final_seq = seq.wrapping_add(2) & SEQ_MASK;
        self.state[row].store(
            Self::pack_state(final_seq, line_type, wrapped),
            Ordering::Release,
        );
        self.dirty.fetch_or(1u64 << row, Ordering::Release);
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
        let (seq, lt, _) = Self::unpack_state(old);
        self.state[row].store(Self::pack_state(seq, lt, wrapped), Ordering::Release);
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
        let (seq, _, wrapped) = Self::unpack_state(old);
        self.state[row].store(Self::pack_state(seq, line_type, wrapped), Ordering::Release);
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
        let all = self.dirty.swap(0, Ordering::AcqRel);
        if phys_start == 0 && phys_end >= PAGE_ROWS {
            return all;
        }
        let mask = if phys_end >= PAGE_ROWS {
            !((1u64 << phys_start) - 1)
        } else {
            ((1u64 << phys_end) - 1) & !((1u64 << phys_start) - 1)
        };
        all & mask
    }
}

// SAFETY: Page uses UnsafeCell for interior mutability but all
// read/write access is synchronised through atomic seq numbers,
// making it safe to share across threads.
unsafe impl Send for Page {}
unsafe impl Sync for Page {}
