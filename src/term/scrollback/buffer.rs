use std::{
    collections::VecDeque,
    mem,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI64, AtomicU16, AtomicU64, AtomicUsize, Ordering},
    },
};

use crate::term::scrollback::{Cell, LINE_NORMAL, Page};

/// Grow-only list of fixed-size pages backed by `Arc<Page>` so the lock is
/// released before any per-page lock-free row access.
struct PageList {
    pages: VecDeque<Arc<Page>>,
    /// Monotonic counter – total rows ever written.
    total_rows: usize,
    /// Absolute row index of the first *valid* (non-evicted) row.
    first_row: usize,
    /// Absolute row index of the first row in the front page. Pages are only
    /// dropped whole, so this stays aligned with `pages.front()`.
    first_page_abs_start: usize,
    max_rows: usize,
}

impl PageList {
    fn new(max_rows: usize) -> Self {
        Self {
            pages: VecDeque::new(),
            total_rows: 0,
            first_row: 0,
            first_page_abs_start: 0,
            max_rows,
        }
    }

    /// Number of currently-valid (non-evicted) rows.
    fn len(&self) -> usize {
        self.total_rows.saturating_sub(self.first_row)
    }

    /// Convert a 0-based *logical* row (relative to `first_row`) into
    /// a page and its 0-based local row number.
    fn locate(&self, logical: usize) -> Option<(usize, &Arc<Page>, usize)> {
        if logical >= self.len() {
            return None;
        }
        let absolute = self.first_row + logical;
        let mut offset = self.first_page_abs_start;
        for (i, page) in self.pages.iter().enumerate() {
            if absolute < offset + page.row_count() {
                return Some((i, page, absolute - offset));
            }
            offset += page.row_count();
        }
        None
    }

    /// Evict the oldest rows so that `len()` ≤ `max_rows`.
    /// Rows are discarded by bumping `first_row`; whole pages whose rows
    /// fall entirely before the new `first_row` are dropped.
    fn evict(&mut self) {
        let excess = self.len().saturating_sub(self.max_rows);
        if excess == 0 {
            return;
        }
        let new_first = self.first_row + excess;
        self.first_row = new_first;

        // Drop pages whose rows are entirely before new_first.
        let mut offset = self.first_page_abs_start;
        while let Some(page) = self.pages.front() {
            if offset + page.row_count() <= new_first {
                offset += page.row_count();
                self.first_page_abs_start = offset;
                self.pages.pop_front();
            } else {
                break;
            }
        }
    }

    fn flush_dirty_range(&self, logical_start: usize, logical_end: usize) -> Vec<usize> {
        let len = self.len();
        if logical_start >= logical_end || logical_start >= len {
            return Vec::new();
        }
        let end = logical_end.min(len);
        let abs_start = self.first_row + logical_start;
        let abs_end = self.first_row + end;

        let mut offset = self.first_page_abs_start;
        let mut result = Vec::new();

        for page in self.pages.iter() {
            let page_start = offset;
            let page_end = offset + page.row_count();

            if page_end <= abs_start {
                offset = page_end;
                continue;
            }
            if page_start >= abs_end {
                break;
            }

            let local_start = abs_start.saturating_sub(page_start);
            let local_end = if abs_end < page_end {
                abs_end - page_start
            } else {
                page.row_count()
            };

            if local_start < local_end {
                let bits = page.flush_dirty_bits(local_start, local_end);
                let mut remaining = bits;
                while remaining != 0 {
                    let bit = remaining.trailing_zeros() as usize;
                    remaining &= remaining - 1;
                    result.push(page_start + bit);
                }
            }

            offset = page_end;
            if offset >= abs_end {
                break;
            }
        }

        // Convert absolute → logical
        if !result.is_empty() {
            for r in &mut result {
                *r = r.saturating_sub(self.first_row);
            }
        }
        result
    }
}

pub struct PageRows {
    /// Flat row-major cells (`rows * cols`).
    pub cells: Vec<Cell>,
    pub cols: usize,
    pub wrapped: Vec<bool>,
    pub line_types: Vec<u8>,
    pub start: usize,
}

impl PageRows {
    pub fn row_count(&self) -> usize {
        self.cells.len().checked_div(self.cols).unwrap_or(0)
    }

    pub fn row(&self, index: usize) -> &[Cell] {
        let start = index * self.cols;
        &self.cells[start..start + self.cols]
    }
}

pub struct ScrollbackBuffer {
    inner: Mutex<PageList>,
    cols: usize,

    alt_cells: Box<[std::cell::UnsafeCell<Cell>]>,
    alt_state: Box<[AtomicU16]>,
    pub alt_rows: AtomicUsize,
    pub is_alt: AtomicBool,
    pub keyboard_state: AtomicU64,
    pub reader: AtomicI64,
    pub is_closed: AtomicBool,
    pub clipboard_pending: AtomicBool,
    pub clipboard_data: Mutex<String>,
    pub cursor_state: AtomicU64,
    pub cursor_gen: AtomicU64,
}

impl ScrollbackBuffer {
    pub fn new(cols: usize, rows: usize, max_rows: usize) -> Self {
        // Allocate alt-screen storage for the full scrollback capacity so that
        // vertical resizes cannot outrun the allocated buffers.
        let alt_rows_cap = max_rows.max(rows).max(1);
        let alt_n = alt_rows_cap * cols;
        let mut alt_v = Vec::with_capacity(alt_n);
        for _ in 0..alt_n {
            alt_v.push(std::cell::UnsafeCell::new(Cell::BLANK));
        }
        let mut alt_s = Vec::with_capacity(alt_rows_cap);
        for _ in 0..alt_rows_cap {
            alt_s.push(AtomicU16::new(0));
        }

        Self {
            inner: Mutex::new(PageList::new(max_rows)),
            cols,
            alt_cells: alt_v.into_boxed_slice(),
            alt_state: alt_s.into_boxed_slice(),
            alt_rows: AtomicUsize::new(rows),
            is_alt: AtomicBool::new(false),
            keyboard_state: AtomicU64::new(0),
            reader: AtomicI64::new(0),
            is_closed: AtomicBool::new(false),
            clipboard_pending: AtomicBool::new(false),
            clipboard_data: Mutex::new(String::new()),
            cursor_state: AtomicU64::new(0),
            cursor_gen: AtomicU64::new(0),
        }
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Opaque epoch – changes when pages are added/removed.  Callers use
    /// this to detect structural shifts (like the old circular-buffer
    /// head pointer).
    pub fn epoch(&self) -> u64 {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        // Include both page count (growth) and first_row (eviction) so a
        // full-page eviction that keeps the page count constant is detected.
        (inner.first_row as u64) ^ ((inner.pages.len() as u64) << 48)
    }

    pub fn max_rows(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .max_rows
    }

    /// Alias kept for compatibility.
    pub fn capacity(&self) -> usize {
        self.max_rows()
    }

    fn ensure_last_page(&self, inner: &mut PageList) {
        if inner.pages.is_empty() || inner.pages.back().unwrap().is_full() {
            inner.pages.push_back(Arc::new(Page::new(self.cols)));
        }
    }

    /// Keep the viewport anchored to the same historical content when rows are
    /// appended while the user has scrolled back into the scrollback.
    ///
    /// `reader` counts rows from the bottom. Appending a row moves the bottom
    /// down by one, so adding one to `reader` keeps `viewport_start` fixed.
    /// At the very bottom (`reader == 0`) this is a no-op, which preserves the
    /// normal "follow the output" behaviour.
    fn anchor_reader_after_push(&self, pushed: usize) {
        if pushed == 0 {
            return;
        }
        let max_reader = self
            .len()
            .saturating_sub(self.alt_rows.load(Ordering::Acquire)) as i64;
        // Atomic update so a concurrent GUI scroll is never overwritten.
        let _ = self
            .reader
            .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                if current <= 0 {
                    None
                } else {
                    let next = current.saturating_add(pushed as i64).min(max_reader);
                    (next != current).then_some(next)
                }
            });
    }

    pub fn push_blank(&self, ec: Cell) -> usize {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_last_page(&mut inner);
        inner
            .pages
            .back()
            .unwrap()
            .push_blank_raw(ec, false, LINE_NORMAL);
        let abs_row = inner.total_rows;
        inner.total_rows += 1;
        inner.evict();
        let logical = abs_row.saturating_sub(inner.first_row);
        drop(inner);
        self.anchor_reader_after_push(1);
        logical
    }

    pub fn push_blank_wrapped(&self, ec: Cell) -> usize {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_last_page(&mut inner);
        inner
            .pages
            .back()
            .unwrap()
            .push_blank_raw(ec, true, LINE_NORMAL);
        let abs_row = inner.total_rows;
        inner.total_rows += 1;
        inner.evict();
        let logical = abs_row.saturating_sub(inner.first_row);
        drop(inner);
        self.anchor_reader_after_push(1);
        logical
    }

    pub fn push_row(&self, cells: &[Cell], wrapped: bool) -> usize {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_last_page(&mut inner);
        inner
            .pages
            .back()
            .unwrap()
            .push_row_raw(cells, wrapped, LINE_NORMAL);
        let abs_row = inner.total_rows;
        inner.total_rows += 1;
        inner.evict();
        let logical = abs_row.saturating_sub(inner.first_row);
        drop(inner);
        self.anchor_reader_after_push(1);
        logical
    }

    pub fn push_blanks(&self, n: usize, ec: Cell) {
        if n == 0 {
            return;
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for _ in 0..n {
            self.ensure_last_page(&mut inner);
            inner
                .pages
                .back()
                .unwrap()
                .push_blank_raw(ec, false, LINE_NORMAL);
            inner.total_rows += 1;
        }
        inner.evict();
        drop(inner);
        self.anchor_reader_after_push(n);
    }

    pub fn set_wrapped(&self, logical: usize, wrapped: bool) {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, page, row)) = inner.locate(logical) {
            page.set_wrapped(row, wrapped);
        }
    }

    pub fn is_wrapped(&self, logical: usize) -> bool {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner
            .locate(logical)
            .map(|(_, p, r)| p.is_wrapped(r))
            .unwrap_or(false)
    }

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

    fn alt_contains(&self, logical: usize) -> bool {
        if !self.is_alt.load(Ordering::Acquire) {
            return false;
        }
        let len = self.len();
        let alt_rows = self.alt_rows.load(Ordering::Acquire);
        len.saturating_sub(alt_rows) <= logical && logical < len
    }

    pub fn read_row(&self, logical: usize, out: &mut [Cell]) -> Option<(bool, u8)> {
        if out.len() < self.cols {
            return None;
        }

        // ALT screen path
        if self.alt_contains(logical) {
            let len = self.len();
            let alt_rows = self.alt_rows.load(Ordering::Acquire);
            let alt_row = logical - len.saturating_sub(alt_rows);
            if alt_row < alt_rows {
                const SPIN_LIMIT: usize = 100;
                let start = alt_row * self.cols;
                let mut spins = 0;
                loop {
                    let s1 = self.alt_state[alt_row].load(Ordering::Acquire);
                    if s1 & 1 == 0 {
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                self.alt_cells[start].get() as *const Cell,
                                out.as_mut_ptr(),
                                self.cols,
                            );
                        }
                        let s2 = self.alt_state[alt_row].load(Ordering::Acquire);
                        if s2 == s1 {
                            return Some((false, LINE_NORMAL));
                        }
                    }
                    spins += 1;
                    if spins >= SPIN_LIMIT {
                        return None;
                    }
                    std::hint::spin_loop();
                }
            }
        }

        // Main screen path
        let (page, row_in_page) = {
            let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let (_, p, r) = inner.locate(logical)?;
            (Arc::clone(p), r)
        };
        page.read_row(row_in_page, out)
    }

    pub fn with_row<F, R>(&self, logical: usize, mut f: F) -> Option<R>
    where
        F: FnMut(&[Cell]) -> R,
    {
        let (page, row_in_page) = {
            let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let (_, p, r) = inner.locate(logical)?;
            (Arc::clone(p), r)
        };
        page.with_row(row_in_page, &mut f)
    }

    pub fn with_row_mut<F, R>(&self, logical: usize, f: F) -> Option<R>
    where
        F: FnOnce(&mut [Cell]) -> R,
    {
        let (page, row_in_page) = {
            let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let (_, p, r) = inner.locate(logical)?;
            (Arc::clone(p), r)
        };
        page.with_row_mut(row_in_page, f)
    }

    /// Read all rows from the page containing `logical_row` into a local
    /// buffer using a **single** Mutex lock.  Subsequent accesses to rows
    /// in the same page can read from the returned `Vec` lock-free.
    pub fn read_page_rows(&self, logical_row: usize) -> Option<PageRows> {
        let (page_arc, page_logical_start, skip_rows) = {
            let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let (page_idx, p, _r) = inner.locate(logical_row)?;

            // Absolute row index of the first row in this page. Reflow operates
            // in logical coordinates, so convert it. Pages may begin before
            // `first_row` (partial eviction), in which case the leading rows are
            // stale and must be skipped.
            let mut absolute_start = inner.first_page_abs_start;
            for (i, _) in inner.pages.iter().enumerate() {
                if i == page_idx {
                    break;
                }
                absolute_start += inner.pages[i].row_count();
            }
            let skip = inner.first_row.saturating_sub(absolute_start);
            let logical_start = absolute_start.saturating_sub(inner.first_row);
            (Arc::clone(p), logical_start, skip)
        };

        let n = page_arc.row_count();
        let cols = page_arc.cols;
        let start = skip_rows.min(n);
        let rows = n.saturating_sub(start);
        let mut cells = Vec::with_capacity(rows * cols);
        cells.resize(rows * cols, Cell::BLANK);
        let mut wrapped = Vec::with_capacity(rows);
        let mut line_types = Vec::with_capacity(rows);

        for (idx, r) in (start..n).enumerate() {
            let off = idx * cols;
            page_arc.read_row(r, &mut cells[off..off + cols]);
            wrapped.push(page_arc.is_wrapped(r));
            line_types.push(page_arc.line_type(r));
        }

        Some(PageRows {
            cells,
            cols,
            wrapped,
            line_types,
            start: page_logical_start,
        })
    }

    pub fn line_type(&self, logical: usize) -> u8 {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner
            .locate(logical)
            .map(|(_, p, r)| p.line_type(r))
            .unwrap_or(LINE_NORMAL)
    }

    pub fn set_line_type(&self, logical: usize, line_type: u8) {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, page, row)) = inner.locate(logical) {
            page.set_line_type(row, line_type);
        }
    }

    pub fn mark_row_dirty(&self, logical: usize) {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, page, row)) = inner.locate(logical) {
            page.dirty.fetch_or(1u64 << row, Ordering::Release);
        }
    }

    /// Atomically read and clear dirty bits for logical rows in
    /// `[start, end)` and return the (sorted) list of dirty logical rows.
    pub fn flush_dirty_range(&self, start: usize, end: usize) -> Vec<usize> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .flush_dirty_range(start, end)
    }

    pub fn clear_history(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.pages.clear();
        inner.total_rows = 0;
        inner.first_row = 0;
        inner.first_page_abs_start = 0;
        drop(inner);
        self.reader.store(0, Ordering::Release);
    }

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

    pub fn selected_text(
        &self,
        start_row: usize,
        start_col: usize,
        end_row: usize,
        end_col: usize,
    ) -> String {
        self.selected_text_with_extras(start_row, start_col, end_row, end_col, &[])
    }

    pub fn selected_text_with_extras(
        &self,
        start_row: usize,
        start_col: usize,
        end_row: usize,
        end_col: usize,
        extras: &[super::cell::CellExtra],
    ) -> String {
        let mut result = String::new();
        let mut buf = vec![Cell::BLANK; self.cols];

        for row in start_row..=end_row {
            let wrapped = match self.read_row(row, &mut buf) {
                Some((w, _)) => w,
                None => continue,
            };
            let (left, right) = if row == start_row && row == end_row {
                (
                    start_col.min(self.cols),
                    end_col.min(self.cols).max(start_col.min(self.cols)),
                )
            } else if row == start_row {
                (start_col.min(self.cols), self.cols)
            } else if row == end_row {
                (0, end_col.min(self.cols))
            } else {
                (0, self.cols)
            };

            // Trim trailing blanks for this row segment, but preserve explicit spaces inside.
            let segment = &buf[left.min(self.cols)..right.min(self.cols)];
            let mut end_trim = segment.len();
            while end_trim > 0 {
                let c = segment[end_trim - 1];
                if c.ch == ' ' || c.ch == '\0' || c.ch == super::cell::WIDE_CONT {
                    end_trim -= 1;
                } else {
                    break;
                }
            }
            for c in &segment[..end_trim] {
                if c.ch == super::cell::WIDE_CONT || c.ch == '\0' {
                    continue;
                }
                result.push(if c.ch.is_control() { ' ' } else { c.ch });
                if c.extra_index != 0 {
                    let idx = c.extra_index as usize - 1;
                    if let Some(extra) = extras.get(idx) {
                        for &sc in &extra.suffix[..extra.suffix_len as usize] {
                            result.push(sc);
                        }
                    }
                }
            }

            if row < end_row && !wrapped {
                result.push('\n');
            }
        }

        result
    }

    pub fn read_alt_row(&self, row: usize, out: &mut [Cell]) -> Option<()> {
        if row >= self.alt_state.len() {
            return None;
        }
        let start = row * self.cols;
        let src = unsafe {
            std::slice::from_raw_parts(self.alt_cells[start].get() as *const Cell, self.cols)
        };
        let copy = out.len().min(self.cols);
        out[..copy].copy_from_slice(&src[..copy]);
        Some(())
    }

    pub fn write_alt_row(&self, row: usize, src: &[Cell]) {
        const SEQ_MASK: u16 = 0x1fff;
        let seq = self.alt_state[row].load(Ordering::Relaxed) & SEQ_MASK;
        self.alt_state[row].store(seq.wrapping_add(1), Ordering::Release);

        let start = row * self.cols;
        let dst = unsafe { std::slice::from_raw_parts_mut(self.alt_cells[start].get(), self.cols) };
        let copy_len = src.len().min(self.cols);
        dst[..copy_len].copy_from_slice(&src[..copy_len]);

        let final_seq = seq.wrapping_add(2) & SEQ_MASK;
        self.alt_state[row].store(final_seq, Ordering::Release);
    }

    /// Approximate per-row byte cost used to derive capacity from a byte
    /// budget: `cols * size_of::<Cell>() + 2` (seq number).
    pub fn row_bytes(cols: usize) -> usize {
        cols * mem::size_of::<Cell>() + mem::size_of::<AtomicU16>()
    }
}

impl std::fmt::Debug for ScrollbackBuffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScrollbackBuffer")
            .field("cols", &self.cols)
            .field("alt_rows", &self.alt_rows)
            .field("is_alt", &self.is_alt)
            .field("keyboard_state", &self.keyboard_state)
            .field("reader", &self.reader)
            .field("is_closed", &self.is_closed)
            .field("clipboard_pending", &self.clipboard_pending)
            .field("cursor_gen", &self.cursor_gen)
            .finish_non_exhaustive()
    }
}

unsafe impl Send for ScrollbackBuffer {}
unsafe impl Sync for ScrollbackBuffer {}
