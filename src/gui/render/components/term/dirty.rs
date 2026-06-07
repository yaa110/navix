use std::usize;

use crate::term::ScrollbackBuffer;

/// Outcome of checking dirty rows for a single frame.
pub enum DirtyResult {
    /// Full viewport rebuild needed.
    All,
    /// Only the listed logical rows changed.
    Partial(Vec<usize>),
    /// Nothing changed since last check.
    Clean,
}

/// Tracks per-pane dirty state across frames.
pub struct DirtyTracker {
    last_cols: usize,
    last_head: usize,
    last_viewport_start: usize,
    last_len: usize,
}

impl DirtyTracker {
    /// Creates a new instance of [`DirtyTracker`].
    pub fn new() -> Self {
        Self {
            last_cols: 0,
            last_head: 0,
            last_viewport_start: usize::MAX,
            last_len: 0,
        }
    }

    pub fn check(
        &mut self,
        sb: &ScrollbackBuffer,
        viewport_start: usize,
        viewport_end: usize,
    ) -> DirtyResult {
        let cols = sb.cols();
        let head = sb.head();
        let len = sb.len();
        let end = viewport_end.min(len);

        let force_all = cols != self.last_cols
            || head != self.last_head
            || viewport_start != self.last_viewport_start
            || len < self.last_len;

        self.last_cols = cols;
        self.last_head = head;
        self.last_len = len;
        self.last_viewport_start = viewport_start;

        if force_all {
            return DirtyResult::All;
        }

        let capacity = sb.capacity();
        let phys_start = (head + viewport_start) % capacity;
        let phys_end = (head + end) % capacity;
        let words = sb.dirty_rows_len();

        let mut dirty = Vec::new();
        if phys_start <= phys_end {
            Self::scan_phys_range(
                sb,
                phys_start,
                phys_end,
                head,
                capacity,
                len,
                viewport_start,
                end,
                words,
                &mut dirty,
            );
        } else {
            Self::scan_phys_range(
                sb,
                phys_start,
                capacity,
                head,
                capacity,
                len,
                viewport_start,
                end,
                words,
                &mut dirty,
            );
            if phys_end > 0 {
                Self::scan_phys_range(
                    sb,
                    0,
                    phys_end,
                    head,
                    capacity,
                    len,
                    viewport_start,
                    end,
                    words,
                    &mut dirty,
                );
            }
        }

        if dirty.is_empty() {
            return DirtyResult::Clean;
        }

        dirty.sort_unstable();
        dirty.dedup();
        DirtyResult::Partial(dirty)
    }

    fn scan_phys_range(
        sb: &ScrollbackBuffer,
        phys_start: usize,
        phys_end: usize,
        head: usize,
        capacity: usize,
        len: usize,
        vp_start: usize,
        vp_end: usize,
        num_words: usize,
        out: &mut Vec<usize>,
    ) {
        let w0 = phys_start / 64;
        let w1 = ((phys_end + 63) / 64).min(num_words);

        for w in w0..w1 {
            let bits = sb.flush_dirty_row(w);
            if bits == 0 {
                continue;
            }
            let base = w * 64;
            let mut remaining = bits;
            while remaining != 0 {
                let bit = remaining.trailing_zeros() as usize;
                remaining &= remaining - 1;
                let phys = base + bit;
                // Only consider bits within the requested physical range
                if phys < phys_start || phys >= phys_end {
                    if phys_start > phys_end {
                        // Wrapped range: accept phys >= phys_start OR phys < phys_end
                        // Already handled by splitting into two calls
                    }
                    continue;
                }
                let logical = (phys + capacity - head) % capacity;
                if logical >= vp_start && logical < vp_end && logical < len {
                    out.push(logical);
                }
            }
        }
    }
}
