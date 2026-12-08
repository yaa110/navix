use crate::term::{
    pty::{PtyHandle, Selection},
    scrollback::ScrollbackBuffer,
};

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
    last_selection: Option<Selection>,
    last_pty_id: Option<u64>,
    last_origin: Option<(f32, f32, f32, f32)>,
    last_is_alt: bool,
    last_scroll_subpixel: i32,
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
            last_selection: None,
            last_pty_id: None,
            last_origin: None,
            last_is_alt: false,
            last_scroll_subpixel: 0,
        }
    }
}

impl DirtyTracker {
    pub fn check(
        &mut self,
        sb: &ScrollbackBuffer,
        viewport_start: usize,
        viewport_end: usize,
        pty: &PtyHandle,
        origin: (f32, f32, f32, f32),
    ) -> DirtyResult {
        let cols = sb.cols();
        let epoch = sb.epoch();
        let len = sb.len();
        let end = viewport_end.min(len);
        let selection = pty.selection.get();
        let active_selection = if selection.active {
            Some(selection)
        } else {
            None
        };

        let is_alt = sb.is_alt.load(std::sync::atomic::Ordering::Acquire);
        let scroll_subpixel = if is_alt {
            0
        } else {
            (pty.scroll_accum.get().clamp(0.0, 0.9999) * 1000.0) as i32
        };

        // Cursor movement is handled by the separate cursor overlay (drawn in
        // the final compositing pass), so `cursor_gen` must NOT force a full
        // text rebuild. Selection, pane identity, alt-screen transitions,
        // sub-pixel scroll offset, and pane position do.
        let force_all = cols != self.last_cols
            || epoch != self.last_epoch
            || viewport_start != self.last_viewport_start
            || len < self.last_len
            || is_alt != self.last_is_alt
            || scroll_subpixel != self.last_scroll_subpixel
            || self.last_selection != active_selection
            || self.last_pty_id != Some(pty.pty_id.0)
            || self.last_origin != Some(origin);

        self.last_cols = cols;
        self.last_epoch = epoch;
        self.last_len = len;
        self.last_viewport_start = viewport_start;
        self.last_is_alt = is_alt;
        self.last_scroll_subpixel = scroll_subpixel;
        self.last_selection = active_selection;
        self.last_pty_id = Some(pty.pty_id.0);
        self.last_origin = Some(origin);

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
