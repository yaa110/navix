use std::{
    collections::VecDeque,
    mem,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicI64, AtomicU16, AtomicU64, AtomicUsize, Ordering},
    },
};

use crate::term::scrollback::{Cell, LINE_NORMAL, PAGE_ROWS, Page};

/// Grow-only list of fixed-size pages backed by `Arc<Page>` so the lock is
/// released before any per-page lock-free row access.
struct PageList {
    pages: VecDeque<Arc<Page>>,
    /// Recycled evicted pages ready for O(1) reuse without heap allocation.
    free_pages: Vec<Arc<Page>>,
    /// Monotonic counter – total rows ever written.
    total_rows: usize,
    /// Absolute row index of the first *valid* (non-evicted) row.
    first_row: usize,
    /// Absolute row index of the first row in the front page. Pages are only
    /// dropped whole, so this stays aligned with `pages.front()`.
    first_page_abs_start: usize,
    /// Incremented whenever history is cleared so `epoch()` detects resets even
    /// if `first_row` stays 0 and `len` is subsequently restored.
    clear_gen: u64,
    max_rows: usize,
}

impl PageList {
    fn new(max_rows: usize) -> Self {
        Self {
            pages: VecDeque::new(),
            free_pages: Vec::with_capacity(4),
            total_rows: 0,
            first_row: 0,
            first_page_abs_start: 0,
            clear_gen: 0,
            max_rows,
        }
    }

    /// Number of currently-valid (non-evicted) rows.
    fn len(&self) -> usize {
        self.total_rows.saturating_sub(self.first_row)
    }

    /// Convert a 0-based *logical* row (relative to `first_row`) into
    /// a page and its 0-based local row number in O(1) time.
    ///
    /// Invariant: every non-final page in `pages` has exactly `PAGE_ROWS` rows
    /// (pages are only pushed when the back page is full, and only popped whole).
    fn locate(&self, logical: usize) -> Option<(usize, &Arc<Page>, usize)> {
        if logical >= self.len() {
            return None;
        }
        let absolute = self.first_row + logical;
        let rel = absolute.checked_sub(self.first_page_abs_start)?;
        let page_idx = rel / PAGE_ROWS;
        let row_in_page = rel % PAGE_ROWS;
        let page = self.pages.get(page_idx)?;
        if row_in_page < page.row_count() {
            Some((page_idx, page, row_in_page))
        } else {
            None
        }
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

        // Drop pages whose rows are entirely before new_first, recycling
        // unshared pages to avoid heap allocation churn during continuous scroll.
        let mut offset = self.first_page_abs_start;
        while let Some(page) = self.pages.front() {
            if offset + page.row_count() <= new_first {
                offset += page.row_count();
                self.first_page_abs_start = offset;
                if let Some(popped) = self.pages.pop_front()
                    && self.free_pages.len() < 4
                    && let Ok(mut owned) = Arc::try_unwrap(popped)
                {
                    let cols = owned.cols;
                    owned.clear(cols);
                    self.free_pages.push(Arc::new(owned));
                }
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

        let start_page = abs_start.saturating_sub(self.first_page_abs_start) / PAGE_ROWS;
        let mut offset = self.first_page_abs_start + start_page * PAGE_ROWS;
        let mut result = Vec::new();

        for page in self.pages.iter().skip(start_page) {
            let page_start = offset;
            let page_end = offset + page.row_count();

            if page_start >= abs_end {
                break;
            }
            if page_end <= abs_start {
                offset = page_end;
                continue;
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

    fn flush_dirty_range_with_cols(
        &self,
        logical_start: usize,
        logical_end: usize,
    ) -> Vec<(usize, usize, usize)> {
        let len = self.len();
        if logical_start >= logical_end || logical_start >= len {
            return Vec::new();
        }
        let end = logical_end.min(len);
        let abs_start = self.first_row + logical_start;
        let abs_end = self.first_row + end;

        let start_page = abs_start.saturating_sub(self.first_page_abs_start) / PAGE_ROWS;
        let mut offset = self.first_page_abs_start + start_page * PAGE_ROWS;
        let mut result = Vec::new();

        for page in self.pages.iter().skip(start_page) {
            let page_start = offset;
            let page_end = offset + page.row_count();

            if page_start >= abs_end {
                break;
            }
            if page_end <= abs_start {
                offset = page_end;
                continue;
            }

            let local_start = abs_start.saturating_sub(page_start);
            let local_end = if abs_end < page_end {
                abs_end - page_start
            } else {
                page.row_count()
            };

            if local_start < local_end {
                page.flush_dirty_with_cols(
                    local_start,
                    local_end,
                    page_start,
                    self.first_row,
                    &mut result,
                );
            }

            offset = page_end;
            if offset >= abs_end {
                break;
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
    inner: RwLock<PageList>,
    cols: usize,
    max_rows: usize,
    /// Lock-free atomic shadow of `inner.len()` for O(1) wait-free reads.
    cached_len: AtomicUsize,
    /// Lock-free atomic shadow of `inner.first_row` for O(1) wait-free reads.
    cached_first_row: AtomicUsize,
    /// Lock-free atomic shadow of `inner.clear_gen` for O(1) wait-free reads.
    cached_clear_gen: AtomicU64,
    /// Lock-free atomic shadow of `inner.epoch()` for O(1) wait-free reads.
    cached_epoch: AtomicU64,

    alt_cells: RwLock<Vec<Cell>>,
    pub alt_rows: AtomicUsize,
    pub is_alt: AtomicBool,
    /// True while DEC Mode 2026 (Synchronized Output) is active so the GUI
    /// renderer holds the previous frame instead of flushing half-drawn rows.
    pub sync_output: AtomicBool,
    /// Monotonic counter incremented on every `CSI ? 2026 l` (end of a
    /// completed synchronized frame) so rapid back-to-back sync streams (e.g.
    /// `sync_medium_cells`) still present completed frames instead of starving
    /// the renderer when the next `CSI ? 2026 h` begins immediately.
    pub sync_completed_gen: AtomicU64,
    pub keyboard_state: AtomicU64,
    pub reader: AtomicI64,
    pub is_closed: AtomicBool,
    pub clipboard_pending: AtomicBool,
    pub clipboard_data: Mutex<String>,
    pub cursor_state: AtomicU64,
    /// Packed OSC 9;4 progress bar state: `(state << 8) | (progress & 0x7f)`.
    /// `0` means hidden/cleared.
    pub progress_state: std::sync::atomic::AtomicU16,
    /// Latest OSC 0/2 shell window title and monotonic generation counter.
    pub title: Mutex<String>,
    pub title_gen: AtomicU64,
    /// Latest OSC 7 shell working directory (decoded local path).
    pub working_dir: Mutex<Option<String>>,
    /// Published Kitty Graphics images and placements snapshot + generation counter.
    pub kitty_images: RwLock<Arc<crate::term::vte::state::KittyFrameData>>,
    pub kitty_gen: AtomicU64,
    /// Published OSC 8 hyperlink lookup table (`hyperlink_id -> URL`).
    pub hyperlinks: RwLock<rustc_hash::FxHashMap<u32, String>>,
    /// Sorted logical row indices of OSC 133;A prompt starts for prompt jumping.
    pub prompt_rows: RwLock<Vec<usize>>,
    /// Logical row where the active OSC 133 prompt starts, or `-1` when the
    /// shell is not currently sitting at a prompt.
    pub active_prompt_start: AtomicI64,
    /// Main-screen cursor row, retained while the alternate screen is active.
    pub main_cursor_row: AtomicUsize,
    /// Incremented whenever the PTY emits BEL (`\x07`) for inactive-tab indicators.
    pub bell_gen: AtomicU64,
    /// OSC 22 requested mouse pointer shape (`0` = default, `1..` = encoded `CursorIcon`).
    pub pointer_shape: std::sync::atomic::AtomicU8,
    pub cursor_gen: AtomicU64,
}

impl ScrollbackBuffer {
    pub fn new(cols: usize, rows: usize, max_rows: usize) -> Self {
        let alt_rows_cap = rows.max(1);
        let alt_cells = vec![Cell::BLANK; alt_rows_cap * cols];

        Self {
            inner: RwLock::new(PageList::new(max_rows)),
            cols,
            max_rows,
            cached_len: AtomicUsize::new(0),
            cached_first_row: AtomicUsize::new(0),
            cached_clear_gen: AtomicU64::new(0),
            cached_epoch: AtomicU64::new(0),
            alt_cells: RwLock::new(alt_cells),
            alt_rows: AtomicUsize::new(rows),
            is_alt: AtomicBool::new(false),
            sync_output: AtomicBool::new(false),
            sync_completed_gen: AtomicU64::new(0),
            keyboard_state: AtomicU64::new(0),
            reader: AtomicI64::new(0),
            is_closed: AtomicBool::new(false),
            clipboard_pending: AtomicBool::new(false),
            clipboard_data: Mutex::new(String::new()),
            cursor_state: AtomicU64::new(0),
            progress_state: std::sync::atomic::AtomicU16::new(0),
            title: Mutex::new(String::new()),
            title_gen: AtomicU64::new(0),
            working_dir: Mutex::new(None),
            kitty_images: RwLock::new(Arc::new(crate::term::vte::state::KittyFrameData::default())),
            kitty_gen: AtomicU64::new(0),
            hyperlinks: RwLock::new(rustc_hash::FxHashMap::default()),
            prompt_rows: RwLock::new(Vec::new()),
            active_prompt_start: AtomicI64::new(-1),
            main_cursor_row: AtomicUsize::new(0),
            bell_gen: AtomicU64::new(0),
            pointer_shape: std::sync::atomic::AtomicU8::new(0),
            cursor_gen: AtomicU64::new(0),
        }
    }

    /// Returns the latest shell-reported working directory (from OSC 7), if any.
    pub fn working_dir(&self) -> Option<String> {
        self.working_dir
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    #[inline]
    fn sync_cached_meta(&self, inner: &PageList) {
        self.cached_len.store(inner.len(), Ordering::Release);
        self.cached_first_row
            .store(inner.first_row, Ordering::Release);
        self.cached_clear_gen
            .store(inner.clear_gen, Ordering::Release);
        let ep = (inner.first_row as u64) ^ (inner.clear_gen.wrapping_shl(48));
        self.cached_epoch.store(ep, Ordering::Release);
    }

    #[inline]
    pub fn first_row(&self) -> usize {
        self.cached_first_row.load(Ordering::Acquire)
    }

    #[inline]
    pub fn clear_gen(&self) -> u64 {
        self.cached_clear_gen.load(Ordering::Acquire)
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    #[allow(clippy::len_without_is_empty)]
    #[inline]
    pub fn len(&self) -> usize {
        self.cached_len.load(Ordering::Acquire)
    }

    /// Opaque epoch – changes when existing logical row indices shift (eviction)
    /// or history is cleared. Appending new pages at the back does NOT shift
    /// existing logical indices, so scrolled-back viewports stay clean.
    #[inline]
    pub fn epoch(&self) -> u64 {
        self.cached_epoch.load(Ordering::Acquire)
    }

    #[inline]
    pub fn max_rows(&self) -> usize {
        self.max_rows
    }

    /// Returns `(page_abs_start, Arc<Page>)` for `logical` so single-writer
    /// callers (e.g. `GridState`) can cache the active page and perform
    /// subsequent cell writes with zero `PageList` lock acquisitions — even
    /// across scrollback evictions.
    pub fn locate_page_abs(&self, logical: usize) -> Option<(usize, Arc<Page>)> {
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        let (page_idx, page, _) = inner.locate(logical)?;
        let page_abs_start = inner.first_page_abs_start + page_idx * PAGE_ROWS;
        Some((page_abs_start, Arc::clone(page)))
    }

    /// Alias kept for compatibility.
    pub fn capacity(&self) -> usize {
        self.max_rows()
    }

    fn ensure_last_page(&self, inner: &mut PageList) {
        if inner.pages.is_empty() || inner.pages.back().unwrap().is_full() {
            let page = inner
                .free_pages
                .pop()
                .filter(|p| p.cols == self.cols)
                .unwrap_or_else(|| Arc::new(Page::new(self.cols)));
            inner.pages.push_back(page);
        }
    }

    /// Scrolls logical rows `[region_top..=region_bottom]` up by `count` lines
    /// in-place using a single `PageList` read lock and zero heap allocations.
    pub fn scroll_region_up(
        &self,
        region_top: usize,
        region_bottom: usize,
        count: usize,
        ec: Cell,
    ) {
        if region_top > region_bottom || count == 0 {
            return;
        }
        let region_len = region_bottom - region_top + 1;
        let count = count.min(region_len);
        let shift_rows = region_len - count;

        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        let Some((top_p_idx, top_page, top_local)) = inner.locate(region_top) else {
            return;
        };
        let Some((bot_p_idx, _, bot_local)) = inner.locate(region_bottom) else {
            return;
        };
        if top_p_idx == bot_p_idx {
            // Fast path: entire scroll region resides in a single Page.
            let page = Arc::clone(top_page);
            drop(inner);
            page.scroll_rows_up(top_local, bot_local, count, ec);
            return;
        }

        // Region spans 2+ pages: collect only those Arc<Page>s under one lock.
        let first_row = inner.first_row;
        let first_page_abs = inner.first_page_abs_start;
        let page_span = bot_p_idx - top_p_idx + 1;
        let mut stack_pages: [Option<Arc<Page>>; 4] = [None, None, None, None];
        let mut heap_pages: Vec<Arc<Page>> = Vec::new();
        if page_span <= stack_pages.len() {
            for (slot, i) in stack_pages.iter_mut().zip(top_p_idx..=bot_p_idx) {
                *slot = inner.pages.get(i).map(Arc::clone);
            }
        } else {
            heap_pages
                .extend((top_p_idx..=bot_p_idx).filter_map(|i| inner.pages.get(i).map(Arc::clone)));
        }
        drop(inner);

        let locate_in = |logical: usize| -> Option<(&Page, usize)> {
            let abs = first_row + logical;
            let rel = abs.checked_sub(first_page_abs)?;
            let p_idx = rel / PAGE_ROWS;
            let row_in_page = rel % PAGE_ROWS;
            let off = p_idx.checked_sub(top_p_idx)?;
            let page = if page_span <= stack_pages.len() {
                stack_pages.get(off)?.as_deref()?
            } else {
                heap_pages.get(off)?.as_ref()
            };
            Some((page, row_in_page))
        };

        if page_span == 2
            && let (Some(p0), Some(p1)) = (stack_pages[0].as_deref(), stack_pages[1].as_deref())
        {
            let p0_last = p0.row_count().saturating_sub(1);
            let p0_len = p0_last.saturating_sub(top_local) + 1;
            let p1_len = bot_local + 1;
            if count <= p0_len && count <= p1_len {
                // O(1) rotation on both pages + copy only `count` boundary rows.
                p0.scroll_rows_up(top_local, p0_last, count, ec);
                let dst_start = p0_last + 1 - count;
                for i in 0..count {
                    p0.copy_row_from(dst_start + i, p1, i);
                }
                p1.scroll_rows_up(0, bot_local, count, ec);
                return;
            }
        }

        for i in 0..shift_rows {
            let dst_logical = region_top + i;
            let src_logical = dst_logical + count;
            if let (Some((dst_p, dst_r)), Some((src_p, src_r))) =
                (locate_in(dst_logical), locate_in(src_logical))
            {
                dst_p.copy_row_from(dst_r, src_p, src_r);
            }
        }
        // Blank `[region_top + shift_rows ..= region_bottom]` page-by-page.
        let mut cur = region_top + shift_rows;
        while cur <= region_bottom {
            let Some((p, start_r)) = locate_in(cur) else {
                break;
            };
            let max_in_page = p.row_count().saturating_sub(1);
            let rem = region_bottom - cur;
            let end_r = (start_r + rem).min(max_in_page);
            p.fill_rows_blank(start_r, end_r, ec);
            cur += end_r - start_r + 1;
        }
    }

    /// Scrolls logical rows `[region_top..=region_bottom]` down by `count`
    /// lines in-place using a single `PageList` read lock and zero heap
    /// allocations.
    pub fn scroll_region_down(
        &self,
        region_top: usize,
        region_bottom: usize,
        count: usize,
        ec: Cell,
    ) {
        if region_top > region_bottom || count == 0 {
            return;
        }
        let region_len = region_bottom - region_top + 1;
        let count = count.min(region_len);
        let shift_rows = region_len - count;

        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        let Some((top_p_idx, top_page, top_local)) = inner.locate(region_top) else {
            return;
        };
        let Some((bot_p_idx, _, bot_local)) = inner.locate(region_bottom) else {
            return;
        };
        if top_p_idx == bot_p_idx {
            let page = Arc::clone(top_page);
            drop(inner);
            page.scroll_rows_down(top_local, bot_local, count, ec);
            return;
        }

        let first_row = inner.first_row;
        let first_page_abs = inner.first_page_abs_start;
        let page_span = bot_p_idx - top_p_idx + 1;
        let mut stack_pages: [Option<Arc<Page>>; 4] = [None, None, None, None];
        let mut heap_pages: Vec<Arc<Page>> = Vec::new();
        if page_span <= stack_pages.len() {
            for (slot, i) in stack_pages.iter_mut().zip(top_p_idx..=bot_p_idx) {
                *slot = inner.pages.get(i).map(Arc::clone);
            }
        } else {
            heap_pages
                .extend((top_p_idx..=bot_p_idx).filter_map(|i| inner.pages.get(i).map(Arc::clone)));
        }
        drop(inner);

        let locate_in = |logical: usize| -> Option<(&Page, usize)> {
            let abs = first_row + logical;
            let rel = abs.checked_sub(first_page_abs)?;
            let p_idx = rel / PAGE_ROWS;
            let row_in_page = rel % PAGE_ROWS;
            let off = p_idx.checked_sub(top_p_idx)?;
            let page = if page_span <= stack_pages.len() {
                stack_pages.get(off)?.as_deref()?
            } else {
                heap_pages.get(off)?.as_ref()
            };
            Some((page, row_in_page))
        };

        if page_span == 2
            && let (Some(p0), Some(p1)) = (stack_pages[0].as_deref(), stack_pages[1].as_deref())
        {
            let p0_last = p0.row_count().saturating_sub(1);
            let p0_len = p0_last.saturating_sub(top_local) + 1;
            let p1_len = bot_local + 1;
            if count <= p0_len && count <= p1_len {
                // O(1) rotation on both pages + copy only `count` boundary rows.
                p1.scroll_rows_down(0, bot_local, count, ec);
                let src_start = p0_last + 1 - count;
                for i in 0..count {
                    p1.copy_row_from(i, p0, src_start + i);
                }
                p0.scroll_rows_down(top_local, p0_last, count, ec);
                return;
            }
        }

        for i in (0..shift_rows).rev() {
            let src_logical = region_top + i;
            let dst_logical = src_logical + count;
            if let (Some((dst_p, dst_r)), Some((src_p, src_r))) =
                (locate_in(dst_logical), locate_in(src_logical))
            {
                dst_p.copy_row_from(dst_r, src_p, src_r);
            }
        }
        let blank_end = region_top + count - 1;
        let mut cur = region_top;
        while cur <= blank_end {
            let Some((p, start_r)) = locate_in(cur) else {
                break;
            };
            let max_in_page = p.row_count().saturating_sub(1);
            let rem = blank_end - cur;
            let end_r = (start_r + rem).min(max_in_page);
            p.fill_rows_blank(start_r, end_r, ec);
            cur += end_r - start_r + 1;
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
        if pushed == 0 || self.reader.load(Ordering::Relaxed) <= 0 {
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
        let mut inner = self.inner.write().unwrap_or_else(|e| e.into_inner());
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
        self.sync_cached_meta(&inner);
        drop(inner);
        self.anchor_reader_after_push(1);
        logical
    }

    pub fn push_blank_wrapped(&self, ec: Cell) -> usize {
        let mut inner = self.inner.write().unwrap_or_else(|e| e.into_inner());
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
        self.sync_cached_meta(&inner);
        drop(inner);
        self.anchor_reader_after_push(1);
        logical
    }

    pub fn push_row(&self, cells: &[Cell], wrapped: bool) -> usize {
        let mut inner = self.inner.write().unwrap_or_else(|e| e.into_inner());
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
        self.sync_cached_meta(&inner);
        drop(inner);
        self.anchor_reader_after_push(1);
        logical
    }

    pub fn push_blanks(&self, n: usize, ec: Cell) {
        if n == 0 {
            return;
        }
        let mut inner = self.inner.write().unwrap_or_else(|e| e.into_inner());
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
        self.sync_cached_meta(&inner);
        drop(inner);
        self.anchor_reader_after_push(n);
    }

    pub fn set_wrapped(&self, logical: usize, wrapped: bool) {
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        if let Some((_, page, row)) = inner.locate(logical) {
            page.set_wrapped(row, wrapped);
        }
    }

    pub fn is_wrapped(&self, logical: usize) -> bool {
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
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

    pub fn read_row(&self, logical: usize, out: &mut [Cell]) -> Option<(bool, u8)> {
        if out.len() < self.cols {
            return None;
        }

        // ALT screen path — compute `len` once to avoid TOCTOU underflow.
        if self.is_alt.load(Ordering::Acquire) {
            let len = self.len();
            let alt_rows = self.alt_rows.load(Ordering::Acquire);
            let base = len.saturating_sub(alt_rows);
            if logical >= base && logical < len {
                let alt_row = logical - base;
                if alt_row < alt_rows && self.read_alt_row(alt_row, out).is_some() {
                    return Some((false, LINE_NORMAL));
                }
            }
        }

        self.read_main_row(logical, out)
    }

    /// Reads a row from the main scrollback even while the alternate screen is
    /// active (unlike [`Self::read_row`], which overlays alt rows on the last
    /// viewport rows).
    pub fn read_main_row(&self, logical: usize, out: &mut [Cell]) -> Option<(bool, u8)> {
        if out.len() < self.cols {
            return None;
        }
        let (page, row_in_page) = {
            let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
            let (_, p, r) = inner.locate(logical)?;
            (Arc::clone(p), r)
        };
        page.read_row(row_in_page, out)
    }

    /// Snapshot `count` contiguous logical rows starting at `logical_start`
    /// using at most ONE `PageList` Mutex lock (instead of `count` locks),
    /// then reading cells lock-free via per-row seqlocks.
    ///
    /// Returns `(snapshot, has_extra, had_contended)` where `has_extra` is true
    /// if any cell references `extra_table` and `had_contended` is true if any
    /// existing row failed to snapshot due to concurrent seqlock writes (the
    /// contended row is also re-marked dirty so the next frame heals it).
    pub fn read_rows_batched(
        &self,
        logical_start: usize,
        count: usize,
        pool: &mut Vec<Vec<Cell>>,
    ) -> (Vec<Option<Vec<Cell>>>, bool, bool) {
        let cols = self.cols;
        let mut snapshot: Vec<Option<Vec<Cell>>> = Vec::with_capacity(count);
        let mut has_extra = false;
        let mut had_contended = false;
        if count == 0 || cols == 0 {
            return (snapshot, false, false);
        }

        if self.is_alt.load(Ordering::Acquire) {
            let len = self.len();
            let alt_rows = self.alt_rows.load(Ordering::Acquire);
            let base = len.saturating_sub(alt_rows);
            let guard = self.alt_cells.read().unwrap_or_else(|e| e.into_inner());
            for screen_row in 0..count {
                let logical = logical_start + screen_row;
                let mut row_buf = pool.pop().unwrap_or_else(|| vec![Cell::BLANK; cols]);
                row_buf.resize(cols, Cell::BLANK);
                let ok = if logical >= base && logical < len {
                    let alt_row = logical - base;
                    if alt_row < alt_rows {
                        let start = alt_row * cols;
                        let end = start + cols;
                        if end <= guard.len() {
                            row_buf.copy_from_slice(&guard[start..end]);
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                };
                if ok {
                    if !has_extra && row_buf.iter().any(|c| c.extra_index != 0) {
                        has_extra = true;
                    }
                    snapshot.push(Some(row_buf));
                } else {
                    pool.push(row_buf);
                    snapshot.push(None);
                }
            }
            return (snapshot, has_extra, false);
        }

        // Main screen: acquire PageList RwLock::read ONCE to clone the 1-2 Arc<Page>s
        // covering [logical_start, logical_start + count), then drop the lock
        // before copying any cells.
        let (pages, first_row, first_page_abs_start, len) = {
            let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
            let len = inner.len();
            if logical_start >= len {
                return (vec![None; count], false, false);
            }
            let end = (logical_start + count).min(len);
            let abs_start = inner.first_row + logical_start;
            let abs_end = inner.first_row + end;
            let start_page = abs_start.saturating_sub(inner.first_page_abs_start) / PAGE_ROWS;
            let end_page =
                (abs_end.saturating_sub(1)).saturating_sub(inner.first_page_abs_start) / PAGE_ROWS;
            let mut cloned: Vec<(usize, Arc<Page>)> =
                Vec::with_capacity(end_page.saturating_sub(start_page) + 1);
            for p_idx in start_page..=end_page {
                if let Some(p) = inner.pages.get(p_idx) {
                    cloned.push((p_idx, Arc::clone(p)));
                }
            }
            (cloned, inner.first_row, inner.first_page_abs_start, len)
        };

        let base_page_idx = pages.first().map(|(i, _)| *i).unwrap_or(0);
        for screen_row in 0..count {
            let logical = logical_start + screen_row;
            if logical >= len {
                snapshot.push(None);
                continue;
            }
            let abs = first_row + logical;
            let Some(rel) = abs.checked_sub(first_page_abs_start) else {
                snapshot.push(None);
                continue;
            };
            let p_idx = rel / PAGE_ROWS;
            let row_in_page = rel % PAGE_ROWS;
            let Some((_, page)) = p_idx
                .checked_sub(base_page_idx)
                .and_then(|off| pages.get(off))
            else {
                snapshot.push(None);
                continue;
            };
            let mut row_buf = pool.pop().unwrap_or_else(|| vec![Cell::BLANK; cols]);
            row_buf.resize(cols, Cell::BLANK);
            if page.read_row(row_in_page, &mut row_buf).is_some() {
                if !has_extra && row_buf.iter().any(|c| c.extra_index != 0) {
                    has_extra = true;
                }
                snapshot.push(Some(row_buf));
            } else {
                // Concurrent PTY write outlasted the seqlock retry budget:
                // re-mark the row dirty and signal the renderer to retry.
                page.mark_dirty_full(row_in_page);
                had_contended = true;
                pool.push(row_buf);
                snapshot.push(None);
            }
        }
        (snapshot, has_extra, had_contended)
    }

    pub fn with_row<F, R>(&self, logical: usize, mut f: F) -> Option<R>
    where
        F: FnMut(&[Cell]) -> R,
    {
        let (page, row_in_page) = {
            let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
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
            let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
            let (_, p, r) = inner.locate(logical)?;
            (Arc::clone(p), r)
        };
        page.with_row_mut(row_in_page, f)
    }

    pub fn with_row_mut_range<F, R>(
        &self,
        logical: usize,
        dirty_start: usize,
        dirty_end: usize,
        f: F,
    ) -> Option<R>
    where
        F: FnOnce(&mut [Cell]) -> R,
    {
        let (page, row_in_page) = {
            let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
            let (_, p, r) = inner.locate(logical)?;
            (Arc::clone(p), r)
        };
        page.with_row_mut_range(row_in_page, dirty_start, dirty_end, f)
    }

    /// Read all rows from the page containing `logical_row` into a local
    /// buffer using a **single** read lock.  Subsequent accesses to rows
    /// in the same page can read from the returned `Vec` lock-free.
    pub fn read_page_rows(&self, logical_row: usize) -> Option<PageRows> {
        let (page_arc, page_logical_start, skip_rows) = {
            let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
            let (page_idx, p, _r) = inner.locate(logical_row)?;

            // Absolute row index of the first row in this page. Reflow operates
            // in logical coordinates, so convert it. Pages may begin before
            // `first_row` (partial eviction), in which case the leading rows are
            // stale and must be skipped.
            let absolute_start = inner.first_page_abs_start + page_idx * PAGE_ROWS;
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
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        inner
            .locate(logical)
            .map(|(_, p, r)| p.line_type(r))
            .unwrap_or(LINE_NORMAL)
    }

    pub fn set_line_type(&self, logical: usize, line_type: u8) {
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        if let Some((_, page, row)) = inner.locate(logical) {
            page.set_line_type(row, line_type);
        }
    }

    pub fn mark_row_dirty(&self, logical: usize) {
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        if let Some((_, page, row)) = inner.locate(logical) {
            page.mark_dirty_full(row);
        }
    }

    pub fn mark_row_dirty_cols(&self, logical: usize, start_col: usize, end_col: usize) {
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        if let Some((_, page, row)) = inner.locate(logical) {
            page.mark_dirty_cols(row, start_col, end_col);
        }
    }

    /// Atomically read and clear dirty bits for logical rows in
    /// `[start, end)` and return the (sorted) list of dirty logical rows.
    pub fn flush_dirty_range(&self, start: usize, end: usize) -> Vec<usize> {
        self.inner
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .flush_dirty_range(start, end)
    }

    /// Atomically read and clear dirty bits and per-row dirty column spans in
    /// `[start, end)`, returning `(logical_row, col_start, col_end_exclusive)`.
    pub fn flush_dirty_range_with_cols(
        &self,
        start: usize,
        end: usize,
    ) -> Vec<(usize, usize, usize)> {
        self.inner
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .flush_dirty_range_with_cols(start, end)
    }

    pub fn clear_history(&self) {
        let mut inner = self.inner.write().unwrap_or_else(|e| e.into_inner());
        inner.pages.clear();
        inner.total_rows = 0;
        inner.first_row = 0;
        inner.first_page_abs_start = 0;
        inner.clear_gen = inner.clear_gen.wrapping_add(1);
        self.sync_cached_meta(&inner);
        drop(inner);
        self.reader.store(0, Ordering::Release);
    }

    /// Bumps the structural epoch without erasing scrollback history so the
    /// renderer performs a full viewport rebuild (e.g. after `CSI 2 J`) instead
    /// of GPU-blitting stale pixels from the previous viewport.
    pub fn bump_epoch(&self) {
        let mut inner = self.inner.write().unwrap_or_else(|e| e.into_inner());
        inner.clear_gen = inner.clear_gen.wrapping_add(1);
        self.sync_cached_meta(&inner);
    }

    /// Copies live window title and progress-bar state from a previous buffer
    /// (used when `TerminalGrid::resize` or `prepend_history` swaps in a newly
    /// reflowed `ScrollbackBuffer` so pane/tab titles are never lost on split).
    pub fn copy_runtime_meta_from(&self, old: &ScrollbackBuffer) {
        let old_title = old.title.lock().unwrap_or_else(|e| e.into_inner()).clone();
        *self.title.lock().unwrap_or_else(|e| e.into_inner()) = old_title;
        self.title_gen
            .store(old.title_gen.load(Ordering::Acquire), Ordering::Release);
        self.progress_state.store(
            old.progress_state.load(Ordering::Acquire),
            Ordering::Release,
        );
        self.sync_output
            .store(old.sync_output.load(Ordering::Acquire), Ordering::Release);
        self.sync_completed_gen.store(
            old.sync_completed_gen.load(Ordering::Acquire),
            Ordering::Release,
        );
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
            if self.read_row(row, &mut buf).is_none() {
                continue;
            }
            let right_excl = end_col.saturating_add(1).min(self.cols);
            let (left, right) = if row == start_row && row == end_row {
                (
                    start_col.min(self.cols),
                    right_excl.max(start_col.min(self.cols)),
                )
            } else if row == start_row {
                (start_col.min(self.cols), self.cols)
            } else if row == end_row {
                (0, right_excl)
            } else {
                (0, self.cols)
            };

            // Trim trailing blanks for non-wrapped row segments, but preserve
            // trailing spaces on rows that soft-wrap into the next row.
            let wraps_next = row < end_row && self.is_wrapped(row + 1);
            let segment = &buf[left.min(self.cols)..right.min(self.cols)];
            let mut end_trim = segment.len();
            if !wraps_next {
                while end_trim > 0 {
                    let c = segment[end_trim - 1];
                    if c.ch == ' ' || c.ch == '\0' || c.ch == super::cell::WIDE_CONT {
                        end_trim -= 1;
                    } else {
                        break;
                    }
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

            if row < end_row && !self.is_wrapped(row + 1) {
                result.push('\n');
            }
        }

        result
    }

    pub fn read_alt_row(&self, row: usize, out: &mut [Cell]) -> Option<()> {
        if self.cols == 0 {
            return None;
        }
        let guard = self.alt_cells.read().unwrap_or_else(|e| e.into_inner());
        let start = row.checked_mul(self.cols)?;
        let end = start.checked_add(self.cols)?;
        if end > guard.len() {
            return None;
        }
        let copy = out.len().min(self.cols);
        out[..copy].copy_from_slice(&guard[start..start + copy]);
        Some(())
    }

    /// Batched alt-screen publish: skips clean rows with zero locks/memcmp,
    /// acquires `alt_cells.write()` at most ONCE for all dirty rows, and marks
    /// only the changed column spans dirty.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_alt_rows(
        &self,
        alt_cells: &[Cell],
        row_map: &[u16],
        dirty_rows: &mut u128,
        dirty_overflow: &mut bool,
        rows: usize,
        start_logical: usize,
        sb_len: usize,
    ) {
        if self.cols == 0 || rows == 0 {
            return;
        }
        let rows = rows.min(row_map.len());
        let mask = *dirty_rows;
        let overflow = *dirty_overflow;
        if mask == 0 && !overflow {
            return;
        }
        *dirty_rows = 0;
        *dirty_overflow = false;

        let cols = self.cols;
        let needed = rows * cols;
        let mut guard = self.alt_cells.write().unwrap_or_else(|e| e.into_inner());
        if guard.len() < needed {
            guard.resize(needed, Cell::BLANK);
        }
        let mut dirty_spans: Vec<(usize, usize, usize)> = Vec::new();
        for (r, &phys) in row_map[..rows].iter().enumerate() {
            let is_dirty = if r < 128 {
                (mask >> r) & 1 != 0
            } else {
                overflow
            };
            if !is_dirty {
                continue;
            }
            let src_start = phys as usize * cols;
            if src_start + cols > alt_cells.len() {
                continue;
            }
            let src = &alt_cells[src_start..src_start + cols];
            let dst_start = r * cols;
            let dst = &mut guard[dst_start..dst_start + cols];
            if crate::term::scrollback::cells_bytes_eq(dst, src) {
                continue;
            }
            let first = (0..cols).find(|&c| dst[c] != src[c]).unwrap_or(0);
            let last = (0..cols)
                .rev()
                .find(|&c| dst[c] != src[c])
                .map_or(cols, |c| c + 1);
            dst[first..last].copy_from_slice(&src[first..last]);
            let logical = start_logical + r;
            if logical < sb_len {
                dirty_spans.push((logical, first, last));
            }
        }
        drop(guard);
        for (logical, first, last) in dirty_spans {
            self.mark_row_dirty_cols(logical, first, last);
        }
    }

    /// Publishes `src` as alt-screen row `row` only when it differs from the
    /// published copy. Compares in place with a single `memcmp` (no row copy,
    /// no write lock for unchanged rows). Returns the changed column span
    /// `(first_diff, last_diff_exclusive)` when the row was updated.
    pub fn sync_alt_row(&self, row: usize, src: &[Cell]) -> Option<(usize, usize)> {
        if self.cols == 0 {
            return None;
        }
        let start = row.checked_mul(self.cols)?;
        let end = start.checked_add(self.cols)?;
        let span = {
            let guard = self.alt_cells.read().unwrap_or_else(|e| e.into_inner());
            if end <= guard.len() && src.len() == self.cols {
                let cur = &guard[start..end];
                if crate::term::scrollback::cells_bytes_eq(cur, src) {
                    return None;
                }
                let first = (0..self.cols).find(|&c| cur[c] != src[c]).unwrap_or(0);
                let last = (0..self.cols)
                    .rev()
                    .find(|&c| cur[c] != src[c])
                    .map_or(self.cols, |c| c + 1);
                (first, last)
            } else {
                (0, self.cols)
            }
        };
        self.write_alt_row(row, src);
        Some(span)
    }

    pub fn write_alt_row(&self, row: usize, src: &[Cell]) {
        if self.cols == 0 {
            return;
        }
        let Some(start) = row.checked_mul(self.cols) else {
            return;
        };
        let Some(end) = start.checked_add(self.cols) else {
            return;
        };
        let mut guard = self.alt_cells.write().unwrap_or_else(|e| e.into_inner());
        if end > guard.len() {
            guard.resize(end, Cell::BLANK);
        }
        let copy_len = src.len().min(self.cols);
        guard[start..start + copy_len].copy_from_slice(&src[..copy_len]);
        if copy_len < self.cols {
            guard[start + copy_len..end].fill(Cell::BLANK);
        }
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
