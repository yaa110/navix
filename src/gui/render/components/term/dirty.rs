use crate::term::scrollback::ScrollbackBuffer;

/// Outcome of checking dirty rows for a single frame.
#[derive(Clone)]
pub enum DirtyResult {
    /// Full viewport rebuild needed.
    All,
    /// Only the listed logical rows changed.
    Partial(Vec<usize>),
    /// Nothing changed since last check.
    Clean,
}

/// Tracks per-pane dirty state across frames
///
/// Uses the buffer's *epoch* (which increments on structural changes
/// such as page creation or eviction) to detect when the renderer
/// must do a full redraw instead of an incremental one.
pub struct DirtyTracker {
    last_cols: usize,
    last_epoch: u64,
    last_viewport_start: usize,
    last_len: usize,
    last_cursor_gen: u64,
}

impl DirtyTracker {
    /// Creates a new instance of [`DirtyTracker`].
    pub fn new() -> Self {
        Self::default()
    }
}

impl Default for DirtyTracker {
    fn default() -> Self {
        Self {
            last_cols: 0,
            last_epoch: u64::MAX,
            last_viewport_start: usize::MAX,
            last_len: 0,
            last_cursor_gen: u64::MAX,
        }
    }
}

impl DirtyTracker {
    pub fn check(
        &mut self,
        sb: &ScrollbackBuffer,
        viewport_start: usize,
        viewport_end: usize,
    ) -> DirtyResult {
        let cols = sb.cols();
        let epoch = sb.epoch();
        let len = sb.len();
        let end = viewport_end.min(len);

        let cursor_gen = sb.cursor_gen.load(std::sync::atomic::Ordering::Acquire);
        let force_all = cols != self.last_cols
            || epoch != self.last_epoch
            || viewport_start != self.last_viewport_start
            || len < self.last_len
            || cursor_gen != self.last_cursor_gen;

        self.last_cols = cols;
        self.last_epoch = epoch;
        self.last_len = len;
        self.last_viewport_start = viewport_start;
        self.last_cursor_gen = cursor_gen;

        if force_all {
            return DirtyResult::All;
        }

        if viewport_start >= end {
            return DirtyResult::Clean;
        }

        let dirty = sb.flush_dirty_range(viewport_start, end);
        if dirty.is_empty() {
            return DirtyResult::Clean;
        }

        DirtyResult::Partial(dirty)
    }
}
