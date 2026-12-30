use std::{collections::BTreeMap, sync::atomic::Ordering};

use rustc_hash::FxHashSet;

#[cfg(test)]
use crate::term::pty::SelectionMode;
use crate::term::{
    pty::{PtyHandle, Selection},
    scrollback::{self, Cell, ScrollbackBuffer, WIDE_CONT},
};

/// True when a row contains RTL characters whose shaped glyph runs are emitted
/// with true vertical metrics and may overhang into neighboring row bands.
pub(crate) fn row_has_rtl_overhang(cells: &[Cell]) -> bool {
    cells
        .iter()
        .any(|cell| cell.ch != WIDE_CONT && scrollback::is_rtl_char(cell.ch))
}

/// Tracks logical rows whose previous frame could have painted overhanging RTL
/// glyph ink outside their nominal row box.
#[derive(Default)]
pub(crate) struct RtlOverhangTracker {
    rows: FxHashSet<usize>,
}

impl RtlOverhangTracker {
    pub(crate) fn clear(&mut self) {
        self.rows.clear();
    }

    pub(crate) fn record_row(&mut self, logical_row: usize, cells: &[Cell]) {
        if row_has_rtl_overhang(cells) {
            self.rows.insert(logical_row);
        } else {
            self.rows.remove(&logical_row);
        }
    }

    pub(crate) fn retain_visible(&mut self, start: usize, end: usize) {
        self.rows.retain(|&row| row >= start && row < end);
    }

    /// Expands incremental row damage whenever an RTL shaping run's overhang
    /// can spill into neighboring rows. ASCII-only damage is returned untouched
    /// so per-row dirty tracking stays narrow on the normal hot path.
    pub(crate) fn expand_damage(
        &self,
        dirty: DirtyResult,
        cols: usize,
        viewport_start: usize,
        visible_rows: usize,
    ) -> DirtyResult {
        let (is_scroll, delta, rows) = match dirty {
            DirtyResult::Partial(rows) => (false, 0, rows),
            DirtyResult::Scroll { delta, dirty_rows } => (true, delta, dirty_rows),
            other => return other,
        };
        if cols == 0 || visible_rows == 0 || self.rows.is_empty() {
            return if is_scroll {
                DirtyResult::Scroll {
                    delta,
                    dirty_rows: rows,
                }
            } else {
                DirtyResult::Partial(rows)
            };
        }

        let viewport_end = viewport_start.saturating_add(visible_rows);
        let mut expanded: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        let mut add = |row: usize, start: usize, end: usize| {
            if row < viewport_start || row >= viewport_end {
                return;
            }
            let start = start.min(cols);
            let end = end.min(cols);
            if start >= end {
                return;
            }
            expanded
                .entry(row)
                .and_modify(|(s, e)| {
                    *s = (*s).min(start);
                    *e = (*e).max(end);
                })
                .or_insert((start, end));
        };
        for &(row, start, end) in &rows {
            add(row, start, end);
        }

        // With a downward viewport shift, the overhang lane from the cropped
        // row just above the new viewport is blitted into the new top row, and
        // the new top row's own upward overhang is cropped away above the blit.
        if is_scroll
            && delta > 0
            && (self.rows.contains(&viewport_start)
                || (viewport_start > 0 && self.rows.contains(&(viewport_start - 1))))
        {
            add(viewport_start, 0, cols);
        }

        let force_full = |expanded: &mut BTreeMap<usize, (usize, usize)>, row: usize| {
            if row < viewport_start || row >= viewport_end {
                return;
            }
            match expanded.get_mut(&row) {
                Some((start, end)) if *start != 0 || *end != cols => {
                    *start = 0;
                    *end = cols;
                },
                Some(_) => {},
                None => {
                    expanded.insert(row, (0, cols));
                },
            }
        };

        // A changed overhang row must repaint its full horizontal span and both
        // adjacent row bands where its previous glyph ink could have landed.
        for &(row, _, _) in &rows {
            if self.rows.contains(&row) {
                force_full(&mut expanded, row);
                force_full(&mut expanded, row.saturating_sub(1));
                force_full(&mut expanded, row.saturating_add(1));
            }
        }

        // Any row we repaint clears its band: if a neighboring row previously
        // emitted overhanging RTL glyphs, repaint that neighbor too so its ink
        // is restored after the background clear. Repeat for adjacent RTL rows.
        loop {
            let mut changed = false;
            let keys: Vec<usize> = expanded.keys().copied().collect();
            for row in keys {
                for neighbor in [row.checked_sub(1), row.checked_add(1)] {
                    let Some(neighbor) = neighbor else {
                        continue;
                    };
                    if neighbor < viewport_start
                        || neighbor >= viewport_end
                        || !self.rows.contains(&neighbor)
                    {
                        continue;
                    }
                    match expanded.get_mut(&neighbor) {
                        Some((start, end)) if *start != 0 || *end != cols => {
                            *start = 0;
                            *end = cols;
                            changed = true;
                        },
                        Some(_) => {},
                        None => {
                            expanded.insert(neighbor, (0, cols));
                            changed = true;
                        },
                    }
                }
            }
            if !changed {
                break;
            }
        }

        let rows = expanded
            .into_iter()
            .map(|(row, (start, end))| (row, start, end))
            .collect();
        if is_scroll {
            DirtyResult::Scroll {
                delta,
                dirty_rows: rows,
            }
        } else {
            DirtyResult::Partial(rows)
        }
    }
}

/// Outcome of checking dirty rows for a single frame.
#[derive(Clone, Debug)]
pub enum DirtyResult {
    /// Full viewport rebuild needed.
    All,
    /// Viewport shifted vertically by `delta` rows (`> 0` = scrolled down /
    /// new lines at bottom, `< 0` = scrolled up / older lines at top).
    /// After GPU-blitting the surviving rows, only `dirty_rows`
    /// `(logical_row, col_start, col_end_exclusive)` need repainting.
    Scroll {
        delta: isize,
        dirty_rows: Vec<(usize, usize, usize)>,
    },
    /// Only the listed `(logical_row, col_start, col_end_exclusive)` spans changed.
    Partial(Vec<(usize, usize, usize)>),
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
    last_visible_rows: usize,
    last_epoch: u64,
    last_viewport_start: usize,
    last_len: usize,
    last_selection: Option<Selection>,
    last_pty_id: Option<u64>,
    last_origin: Option<(f32, f32, f32, f32)>,
    last_is_alt: bool,
    last_scroll_subpixel: i32,
    last_sync_completed_gen: u64,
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
            last_visible_rows: 0,
            last_epoch: u64::MAX,
            last_viewport_start: usize::MAX,
            last_len: 0,
            last_selection: None,
            last_pty_id: None,
            last_origin: None,
            last_is_alt: false,
            last_scroll_subpixel: 0,
            last_sync_completed_gen: 0,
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
        let selection = pty.selection.get();
        let same_pty = self.last_pty_id == Some(pty.pty_id.0);
        let prev_epoch = self.last_epoch;
        let prev_len = self.last_len;
        let prev_cols = self.last_cols;
        let prev_is_alt = self.last_is_alt;
        let cur_is_alt = sb.is_alt.load(Ordering::Acquire);
        let selection_unchanged = selection.active && self.last_selection == Some(selection);
        let mut result = self.check_with_state(
            sb,
            viewport_start,
            viewport_end,
            pty.pty_id.0,
            selection,
            pty.scroll_accum.get(),
            origin,
        );

        // Like Ghostty/kitty: drop an active selection whenever the terminal
        // screen state changes (entering/exiting alt screen such as closing
        // `git log`/`less` with `q`, column resize/reflow, history clear/eviction,
        // or output rewriting cells under the selection) so a stale highlight
        // never lingers across screen transitions.
        if selection.active
            && same_pty
            && Self::should_clear_selection(
                selection,
                selection_unchanged,
                &result,
                (prev_is_alt, cur_is_alt),
                (prev_cols, sb.cols()),
                (prev_epoch, sb.epoch()),
                (prev_len, sb.len()),
            )
        {
            let mut cleared = selection;
            cleared.active = false;
            pty.selection.set(cleared);
            pty.is_selecting.set(false);
            self.last_selection = None;
            result = DirtyResult::All;
        }
        result
    }

    fn should_clear_selection(
        selection: Selection,
        selection_unchanged: bool,
        result: &DirtyResult,
        is_alt: (bool, bool),
        cols: (usize, usize),
        epoch: (u64, u64),
        len: (usize, usize),
    ) -> bool {
        let (prev_is_alt, cur_is_alt) = is_alt;
        let (prev_cols, cur_cols) = cols;
        let (prev_epoch, cur_epoch) = epoch;
        let (prev_len, cur_len) = len;
        if cur_is_alt != prev_is_alt
            || cur_cols != prev_cols
            || cur_epoch != prev_epoch
            || cur_len < prev_len
        {
            return true;
        }
        if !selection_unchanged {
            return false;
        }
        let (sr, _, er, _) = selection.normalized();
        match result {
            DirtyResult::Partial(rows) => rows.iter().any(|&(r, _, _)| r >= sr && r <= er),
            DirtyResult::Scroll { dirty_rows, .. } => dirty_rows
                .iter()
                .any(|&(r, _, _)| r >= sr && r <= er && r < prev_len),
            DirtyResult::All | DirtyResult::Clean => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn check_with_state(
        &mut self,
        sb: &ScrollbackBuffer,
        viewport_start: usize,
        viewport_end: usize,
        pty_id: u64,
        selection: Selection,
        scroll_accum: f32,
        origin: (f32, f32, f32, f32),
    ) -> DirtyResult {
        let cols = sb.cols();
        let visible_rows = viewport_end.saturating_sub(viewport_start);
        let epoch = sb.epoch();
        let len = sb.len();
        let end = viewport_end.min(len);
        let active_selection = if selection.active {
            Some(selection)
        } else {
            None
        };

        let is_alt = sb.is_alt.load(Ordering::Acquire);
        let scroll_subpixel = if is_alt {
            0
        } else {
            (scroll_accum.clamp(0.0, 0.9999) * 1000.0) as i32
        };

        // Hold the previous rendered frame while DEC 2026 Synchronized Output
        // is active and no synchronized frame has completed since the last
        // render (unless geometry, pane identity, alt-screen state, or
        // selection changed), leaving dirty bits intact until `CSI ? 2026 l`.
        // Load `sync_output` BEFORE `sync_completed_gen` (both Acquire) to pair
        // with `mode.rs` storing `sync_completed_gen` before `sync_output`.
        let sync_active = sb.sync_output.load(Ordering::Acquire);
        let sync_completed_gen = sb.sync_completed_gen.load(Ordering::Acquire);
        if sync_active
            && sync_completed_gen == self.last_sync_completed_gen
            && self.last_cols == cols
            && self.last_visible_rows == visible_rows
            && self.last_is_alt == is_alt
            && self.last_scroll_subpixel == scroll_subpixel
            && self.last_selection == active_selection
            && self.last_pty_id == Some(pty_id)
            && self.last_origin == Some(origin)
        {
            return DirtyResult::Clean;
        }

        // Cursor movement is handled by the separate cursor overlay (drawn in
        // the final compositing pass), so `cursor_gen` must NOT force a full
        // text rebuild. Selection, pane identity, alt-screen transitions,
        // sub-pixel scroll offset, and pane position do.
        let structural_force_all = cols != self.last_cols
            || visible_rows != self.last_visible_rows
            || epoch != self.last_epoch
            || len < self.last_len
            || is_alt != self.last_is_alt
            || scroll_subpixel != self.last_scroll_subpixel
            || self.last_selection != active_selection
            || self.last_pty_id != Some(pty_id)
            || self.last_origin != Some(origin);
        let prev_viewport_start = self.last_viewport_start;
        let prev_len = self.last_len;

        self.last_cols = cols;
        self.last_visible_rows = visible_rows;
        self.last_epoch = epoch;
        self.last_len = len;
        self.last_viewport_start = viewport_start;
        self.last_is_alt = is_alt;
        self.last_scroll_subpixel = scroll_subpixel;
        self.last_sync_completed_gen = sync_completed_gen;
        self.last_selection = active_selection;
        self.last_pty_id = Some(pty_id);
        self.last_origin = Some(origin);

        if structural_force_all {
            // Consume dirty bits even on full rebuilds. Otherwise the stale
            // bits fire a spurious Partial upload on the next frame right
            // after the full rebuild (perpetual redraw / double work).
            if viewport_start < end {
                let _ = sb.flush_dirty_range(viewport_start, end);
            }
            return DirtyResult::All;
        }

        if viewport_start != prev_viewport_start {
            let visible_rows = viewport_end.saturating_sub(viewport_start);
            let delta = if prev_viewport_start == usize::MAX {
                isize::MAX
            } else {
                viewport_start as isize - prev_viewport_start as isize
            };
            if scroll_subpixel == 0
                && !is_alt
                && prev_viewport_start != usize::MAX
                && prev_len >= visible_rows
                && end == viewport_end
                && delta != 0
                && delta.unsigned_abs() * 2 < visible_rows
                && viewport_start < end
            {
                let mut dirty_rows = sb.flush_dirty_range_with_cols(viewport_start, end);
                let shift = delta.unsigned_abs();
                let revealed = if delta > 0 {
                    end.saturating_sub(shift)..end
                } else {
                    viewport_start..(viewport_start + shift).min(end)
                };
                for r in revealed {
                    if let Some(existing) = dirty_rows.iter_mut().find(|(row, _, _)| *row == r) {
                        existing.1 = 0;
                        existing.2 = cols;
                    } else {
                        dirty_rows.push((r, 0, cols));
                    }
                }
                // Large dirty bursts (e.g. vtebench full-grid updates) are
                // cheaper and safer to rebuild as one full viewport pass than
                // to patch row spans over a scroll blit.
                if !selection.active && dirty_rows.len() * 2 >= visible_rows {
                    return DirtyResult::All;
                }
                return DirtyResult::Scroll { delta, dirty_rows };
            }
            if viewport_start < end {
                let _ = sb.flush_dirty_range(viewport_start, end);
            }
            return DirtyResult::All;
        }

        if viewport_start >= end {
            return DirtyResult::Clean;
        }

        let dirty = sb.flush_dirty_range_with_cols(viewport_start, end);
        if dirty.is_empty() {
            return DirtyResult::Clean;
        }
        if !selection.active && dirty.len() * 2 >= visible_rows {
            return DirtyResult::All;
        }

        DirtyResult::Partial(dirty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::scrollback::Cell;

    fn cells_with_text(text: &str, cols: usize) -> Vec<Cell> {
        let mut cells = vec![Cell::BLANK; cols];
        for (i, ch) in text.chars().take(cols).enumerate() {
            cells[i].ch = ch;
        }
        cells
    }

    #[test]
    fn rtl_overhang_tracker_detects_rtl_rows_only() {
        let cols = 24;
        let arabic = cells_with_text("سلام دنیاabc", cols);
        let ascii = cells_with_text("hello world", cols);
        assert!(row_has_rtl_overhang(&arabic));
        assert!(!row_has_rtl_overhang(&ascii));
    }

    #[test]
    fn clearing_rtl_row_expands_damage_to_overhang_neighbor_rows() {
        let cols = 24;
        let arabic = cells_with_text("سلام دنیاabc", cols);
        let mut tracker = RtlOverhangTracker::default();
        tracker.record_row(2, &arabic);

        // The shell may only rewrite the prompt columns, but redrawing the row
        // also has to clear/repaint the row band above and below where shaped
        // RTL glyphs may have painted overhanging ink.
        let expanded = tracker.expand_damage(DirtyResult::Partial(vec![(2, 3, 8)]), cols, 0, 5);
        match expanded {
            DirtyResult::Partial(rows) => {
                assert_eq!(rows, vec![(1, 0, cols), (2, 0, cols), (3, 0, cols)]);
            },
            other => panic!("expected expanded Partial, got {other:?}"),
        }
    }

    #[test]
    fn ascii_partial_damage_stays_narrow_without_rtl_overhang() {
        let cols = 24;
        let tracker = RtlOverhangTracker::default();
        let dirty = DirtyResult::Partial(vec![(2, 3, 8)]);
        let expanded = tracker.expand_damage(dirty.clone(), cols, 0, 5);
        match expanded {
            DirtyResult::Partial(rows) => assert_eq!(rows, vec![(2, 3, 8)]),
            other => panic!("expected unchanged Partial, got {other:?}"),
        }
    }

    #[test]
    fn adjacent_rtl_overhang_row_is_repainted_after_neighbor_bg_clear() {
        let cols = 24;
        let arabic = cells_with_text("سلام", cols);
        let mut tracker = RtlOverhangTracker::default();
        tracker.record_row(1, &arabic);

        let expanded = tracker.expand_damage(DirtyResult::Partial(vec![(2, 3, 8)]), cols, 0, 5);
        match expanded {
            DirtyResult::Partial(rows) => {
                assert_eq!(rows, vec![(1, 0, cols), (2, 3, 8)]);
            },
            other => panic!("expected expanded Partial, got {other:?}"),
        }
    }

    #[test]
    fn cleared_rtl_row_stops_tracking_overhang_after_repaint() {
        let cols = 24;
        let arabic = cells_with_text("سلام", cols);
        let blank = vec![Cell::BLANK; cols];
        let mut tracker = RtlOverhangTracker::default();
        tracker.record_row(2, &arabic);
        tracker.record_row(2, &blank);
        let expanded = tracker.expand_damage(DirtyResult::Partial(vec![(2, 3, 8)]), cols, 0, 5);
        match expanded {
            DirtyResult::Partial(rows) => assert_eq!(rows, vec![(2, 3, 8)]),
            other => panic!("expected narrow Partial after clear, got {other:?}"),
        }
    }

    #[test]
    fn scrolling_crops_rtl_overhang_out_of_top_row_damage() {
        let cols = 24;
        let arabic = cells_with_text("سلام", cols);
        let mut tracker = RtlOverhangTracker::default();
        tracker.record_row(4, &arabic);

        // delta=+1 scrolls the old row 4 overhang lane into the new top row 5.
        let expanded = tracker.expand_damage(
            DirtyResult::Scroll {
                delta: 1,
                dirty_rows: vec![(7, 0, cols)],
            },
            cols,
            5,
            4,
        );
        match expanded {
            DirtyResult::Scroll { delta, dirty_rows } => {
                assert_eq!(delta, 1);
                assert_eq!(dirty_rows, vec![(5, 0, cols), (7, 0, cols)]);
            },
            other => panic!("expected expanded Scroll, got {other:?}"),
        }

        // The new top row itself can have RTL glyphs whose upward overhang was
        // cropped above the blitted source rectangle.
        let mut tracker = RtlOverhangTracker::default();
        tracker.record_row(5, &arabic);
        let expanded = tracker.expand_damage(
            DirtyResult::Scroll {
                delta: 1,
                dirty_rows: Vec::new(),
            },
            cols,
            5,
            4,
        );
        match expanded {
            DirtyResult::Scroll { dirty_rows, .. } => {
                assert_eq!(dirty_rows, vec![(5, 0, cols)]);
            },
            other => panic!("expected expanded Scroll, got {other:?}"),
        }
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    fn key(c: &Cell) -> (char, u32, u32, u16, bool) {
        (c.ch, c.fg, c.bg, c.flags, c.extra_index != 0)
    }

    /// Differential test: simulate the renderer's incremental repaint
    /// (scroll blit + dirty column ranges) on a shadow "painted" screen and
    /// verify it always matches the real grid after every frame.
    fn run_fuzz(seed: u64, use_alt: bool) -> Result<(), String> {
        use navix_vte::parser::ParserState;

        use crate::term::{TerminalGrid, vte::handler::TermHandler};
        let (cols, rows) = (30usize, 10usize);
        let mut handler = TermHandler::new(TerminalGrid::new(cols, rows, 8.0, 16.0, 1000));
        let mut parser = ParserState::default();
        let mut rng = Rng(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1);
        let mut tracker = DirtyTracker::new();
        let origin = (0.0, 0.0, 640.0, 200.0);
        let no_sel = Selection::default();
        let mut shadow: Vec<Vec<Cell>> = vec![vec![Cell::BLANK; cols]; rows];
        let mut log = String::new();

        let words = [
            "hello",
            "world",
            "release.yml",
            "src/term/grid.rs:1-2",
            "x",
            "Generating...",
            "é✓",
            "日本",
            "😀",
            "☀️",
        ];
        if use_alt {
            parser = navix_vte::parse(&parser, b"\x1b[?1049h", &mut handler);
        }
        for step in 0..400 {
            let mut chunk = String::new();
            for _ in 0..(1 + rng.below(6)) {
                match rng.below(24) {
                    0 => chunk.push_str("\r\n"),
                    1 => chunk.push('\r'),
                    2 => chunk.push_str(&format!("\x1b[{}A", rng.below(5))),
                    3 => chunk.push_str(&format!("\x1b[{}B", rng.below(5))),
                    4 => chunk.push_str(&format!("\x1b[{}C", rng.below(8))),
                    5 => chunk.push_str(&format!("\x1b[{}D", rng.below(8))),
                    6 => chunk.push_str(&format!("\x1b[{}G", rng.below(31))),
                    7 => chunk.push_str(&format!("\x1b[{};{}H", rng.below(11), rng.below(31))),
                    8 => chunk.push_str(&format!("\x1b[{}K", rng.below(3))),
                    9 => chunk.push_str("\x1b[2K"),
                    10 => chunk.push_str(&format!("\x1b[{}L", rng.below(4))),
                    11 => chunk.push_str(&format!("\x1b[{}M", rng.below(4))),
                    12 => chunk.push_str(&format!("\x1b[{}P", rng.below(6))),
                    13 => chunk.push_str(&format!("\x1b[{}@", rng.below(6))),
                    14 => chunk.push_str(&format!("\x1b[{}X", rng.below(6))),
                    15 => chunk.push_str(&format!("\x1b[{}S", rng.below(3))),
                    16 => chunk.push_str(&format!("\x1b[{}T", rng.below(3))),
                    17 => chunk.push_str(&format!(
                        "\x1b[{}m",
                        [0, 1, 4, 7, 31, 44][rng.below(6) as usize]
                    )),
                    18 => chunk.push_str("\x1b]8;;http://a.b/c\x1b\\"),
                    19 => chunk.push_str("\x1b]8;;\x1b\\"),
                    20 => chunk.push_str("\x1b[J"),
                    21 => {
                        let t = rng.below(rows as u64 - 1);
                        let b = t + 1 + rng.below(rows as u64 - 1 - t);
                        chunk.push_str(&format!("\x1b[{};{}r", t + 1, b + 1));
                    },
                    22 => chunk.push_str("\x1b[r"),
                    _ => chunk.push_str(words[rng.below(words.len() as u64) as usize]),
                }
            }
            log.push_str(&format!("{:?}\n", chunk));
            handler.grid.state.last_marked_row.set(None);
            parser = navix_vte::parse(&parser, chunk.as_bytes(), &mut handler);
            handler.grid.sync_alt_to_scrollback();

            let sb = handler.grid.scrollback();
            let visible = sb.alt_rows.load(Ordering::Acquire);
            let total = sb.len();
            let vs = total.saturating_sub(visible);
            let ve = vs + visible;
            let res = tracker.check_with_state(&sb, vs, ve, 1, no_sel, 0.0, origin);
            let mut actual: Vec<Vec<Cell>> = Vec::new();
            for r in 0..visible {
                let mut buf = vec![Cell::BLANK; cols];
                if sb.read_row(vs + r, &mut buf).is_none() {
                    buf = vec![Cell::BLANK; cols];
                }
                actual.push(buf);
            }
            let paint = |shadow: &mut Vec<Vec<Cell>>, row: usize, s: usize, e: usize| {
                let r = row - vs;
                if r >= visible {
                    return;
                }
                let s = s.saturating_sub(1);
                let e = (e + 1).min(cols);
                if s < e {
                    shadow[r][s..e].copy_from_slice(&actual[r][s..e]);
                }
            };
            match res {
                DirtyResult::All => {
                    shadow[..visible].clone_from_slice(&actual[..visible]);
                },
                DirtyResult::Clean => {},
                DirtyResult::Partial(rows_) => {
                    for (row, s, e) in rows_ {
                        if row >= vs {
                            paint(&mut shadow, row, s, e);
                        }
                    }
                },
                DirtyResult::Scroll { delta, dirty_rows } => {
                    let shift = delta.unsigned_abs();
                    if delta > 0 {
                        for i in 0..visible - shift {
                            shadow[i] = shadow[i + shift].clone();
                        }
                    } else {
                        for i in (shift..visible).rev() {
                            shadow[i] = shadow[i - shift].clone();
                        }
                    }
                    for (row, s, e) in dirty_rows {
                        if row >= vs {
                            paint(&mut shadow, row, s, e);
                        }
                    }
                },
            }
            for r in 0..visible {
                for c in 0..cols {
                    if actual[r][c].ch == WIDE_CONT && shadow[r][c].ch == WIDE_CONT {
                        continue;
                    }
                    if key(&actual[r][c]) != key(&shadow[r][c]) {
                        return Err(format!(
                            "seed {seed} alt={use_alt} step {step}: row {r} col {c} painted {:?} actual {:?}\nlast chunks:\n{}",
                            shadow[r][c],
                            actual[r][c],
                            log.lines().rev().take(6).collect::<Vec<_>>().join("\n")
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn incremental_repaint_matches_grid_main_screen() {
        for seed in 1..300 {
            if let Err(e) = run_fuzz(seed, false) {
                panic!("{e}");
            }
        }
    }

    #[test]
    fn incremental_repaint_matches_grid_alt_screen() {
        for seed in 1..300 {
            if let Err(e) = run_fuzz(seed, true) {
                panic!("{e}");
            }
        }
    }

    #[test]
    fn scroll_marks_all_revealed_rows_full_width_and_falls_back_on_partial_viewport() {
        let cols = 80;
        let visible = 10;
        let sb = ScrollbackBuffer::new(cols, visible, 200);
        for _ in 0..visible {
            sb.push_blank(Cell::BLANK);
        }
        let mut tracker = DirtyTracker::new();
        let origin = (0.0, 0.0, 640.0, 200.0);
        let no_sel = Selection::default();

        // Initial check -> All.
        assert!(matches!(
            tracker.check_with_state(&sb, 0, visible, 1, no_sel, 0.0, origin),
            DirtyResult::All
        ));

        // Append 4 new rows (e.g. 256-color block rows below wrapped text).
        for _ in 0..4 {
            sb.push_blank(Cell::BLANK);
        }
        match tracker.check_with_state(&sb, 4, 4 + visible, 1, no_sel, 0.0, origin) {
            DirtyResult::Scroll { delta, dirty_rows } => {
                assert_eq!(delta, 4);
                for r in 10..14 {
                    assert!(
                        dirty_rows.contains(&(r, 0, cols)),
                        "revealed row {r} must be marked full-width dirty"
                    );
                }
            },
            _ => panic!("expected DirtyResult::Scroll when full viewport scrolls by 4"),
        }

        // If viewport_end > sb.len(), Scroll must fall back to All so unblitted
        // bottom pixels are never left stale.
        assert!(matches!(
            tracker.check_with_state(&sb, 6, 6 + visible, 1, no_sel, 0.0, origin),
            DirtyResult::All
        ));
    }

    #[test]
    fn sync_output_mode_2026_holds_frame_without_flushing_dirty_bits() {
        use std::sync::atomic::Ordering;

        let cols = 20;
        let visible = 5;
        let sb = ScrollbackBuffer::new(cols, visible, 100);
        for _ in 0..visible {
            sb.push_blank(Cell::BLANK);
        }
        let mut tracker = DirtyTracker::new();
        let origin = (0.0, 0.0, 320.0, 160.0);
        let no_sel = Selection::default();

        // First frame -> All.
        assert!(matches!(
            tracker.check_with_state(&sb, 0, visible, 1, no_sel, 0.0, origin),
            DirtyResult::All
        ));

        // Begin synchronized output (DEC 2026) and mutate row 2.
        sb.sync_output.store(true, Ordering::Release);
        sb.with_row_mut(2, |row| {
            row[0] = Cell {
                ch: 'X',
                ..Cell::BLANK
            };
        });

        // Redraw while sync_output is active must return Clean and preserve dirty bits.
        assert!(matches!(
            tracker.check_with_state(&sb, 0, visible, 1, no_sel, 0.0, origin),
            DirtyResult::Clean
        ));

        // End synchronized output: the accumulated dirty row must now be reported.
        sb.sync_completed_gen.fetch_add(1, Ordering::Release);
        sb.sync_output.store(false, Ordering::Release);
        match tracker.check_with_state(&sb, 0, visible, 1, no_sel, 0.0, origin) {
            DirtyResult::Partial(rows) => {
                assert!(
                    rows.iter().any(|&(r, _, _)| r == 2),
                    "dirty row 2 must survive sync_output hold"
                );
            },
            _ => panic!("expected DirtyResult::Partial once sync_output ends"),
        }
    }

    #[test]
    fn back_to_back_sync_output_frames_do_not_starve_renderer() {
        use std::sync::atomic::Ordering;

        let cols = 20;
        let visible = 5;
        let sb = ScrollbackBuffer::new(cols, visible, 100);
        for _ in 0..visible {
            sb.push_blank(Cell::BLANK);
        }
        let mut tracker = DirtyTracker::new();
        let origin = (0.0, 0.0, 320.0, 160.0);
        let no_sel = Selection::default();

        // Initial render.
        assert!(matches!(
            tracker.check_with_state(&sb, 0, visible, 1, no_sel, 0.0, origin),
            DirtyResult::All
        ));

        // Simulate `sync_medium_cells`: frame 1 completes (`CSI ? 2026 l`
        // bumps `sync_completed_gen`), then frame 2 immediately begins
        // (`CSI ? 2026 h` sets `sync_output = true`) before the main thread
        // runs `DirtyTracker::check`.
        sb.with_row_mut(1, |row| {
            row[0] = Cell {
                ch: 'A',
                ..Cell::BLANK
            };
        });
        sb.sync_completed_gen.store(1, Ordering::Release);
        sb.sync_output.store(true, Ordering::Release);

        // Must NOT starve: a completed sync frame arrived since the last render.
        match tracker.check_with_state(&sb, 0, visible, 1, no_sel, 0.0, origin) {
            DirtyResult::Partial(rows) => {
                assert!(rows.iter().any(|&(r, _, _)| r == 1));
            },
            _ => panic!("expected completed back-to-back sync frame to render"),
        }

        // While still inside frame 2 (no new `CSI ? 2026 l` yet), a redraw
        // must hold the frame cleanly without tearing.
        sb.with_row_mut(3, |row| {
            row[0] = Cell {
                ch: 'B',
                ..Cell::BLANK
            };
        });
        assert!(matches!(
            tracker.check_with_state(&sb, 0, visible, 1, no_sel, 0.0, origin),
            DirtyResult::Clean
        ));
    }

    #[test]
    fn large_dirty_burst_forces_full_viewport_redraw() {
        let cols = 20;
        let visible = 10;
        let sb = ScrollbackBuffer::new(cols, visible, 100);
        for _ in 0..visible {
            sb.push_blank(Cell::BLANK);
        }
        let mut tracker = DirtyTracker::new();
        let origin = (0.0, 0.0, 320.0, 200.0);
        let no_sel = Selection::default();
        assert!(matches!(
            tracker.check_with_state(&sb, 0, visible, 1, no_sel, 0.0, origin),
            DirtyResult::All
        ));

        for row in 0..6 {
            sb.with_row_mut(row, |r| {
                r[0] = Cell {
                    ch: 'X',
                    ..Cell::BLANK
                };
            });
        }
        assert!(matches!(
            tracker.check_with_state(&sb, 0, visible, 1, no_sel, 0.0, origin),
            DirtyResult::All
        ));
    }

    #[test]
    fn fractional_scroll_offset_forces_full_viewport_redraw() {
        let cols = 20;
        let visible = 10;
        let sb = ScrollbackBuffer::new(cols, visible, 100);
        for _ in 0..visible * 2 {
            sb.push_blank(Cell::BLANK);
        }
        let mut tracker = DirtyTracker::new();
        let origin = (0.0, 0.0, 320.0, 200.0);
        let no_sel = Selection::default();
        assert!(matches!(
            tracker.check_with_state(&sb, 10, 20, 1, no_sel, 0.0, origin),
            DirtyResult::All
        ));
        assert!(matches!(
            tracker.check_with_state(&sb, 10, 20, 1, no_sel, 0.35, origin),
            DirtyResult::All
        ));
    }

    #[test]
    fn active_selection_clears_on_alt_screen_exit_and_enter_and_resize() {
        let sel = Selection {
            active: true,
            anchor_row: 10,
            anchor_col: 2,
            extent_row: 10,
            extent_col: 12,
            mode: SelectionMode::Char,
        };

        // Exiting alt screen (e.g. pressing `q` in `git log`/`less`) must clear selection
        // even when epoch and scrollback length are unchanged.
        assert!(DirtyTracker::should_clear_selection(
            sel,
            true,
            &DirtyResult::All,
            (true, false),
            (80, 80),
            (0, 0),
            (100, 100),
        ));
        // Even if selection was created on the same frame as alt-screen exit.
        assert!(DirtyTracker::should_clear_selection(
            sel,
            false,
            &DirtyResult::All,
            (true, false),
            (80, 80),
            (0, 0),
            (100, 100),
        ));
        // Entering alt screen must also clear main-screen selection.
        assert!(DirtyTracker::should_clear_selection(
            sel,
            true,
            &DirtyResult::All,
            (false, true),
            (80, 80),
            (0, 0),
            (100, 100),
        ));
        // Column resize/reflow invalidates selection coordinates.
        assert!(DirtyTracker::should_clear_selection(
            sel,
            true,
            &DirtyResult::All,
            (false, false),
            (80, 100),
            (0, 0),
            (100, 100),
        ));
        // Normal user scrollback wheel scrolling (no alt/col/epoch/len change, no dirty row in
        // selection) must preserve the active selection.
        assert!(!DirtyTracker::should_clear_selection(
            sel,
            true,
            &DirtyResult::All,
            (false, false),
            (80, 80),
            (0, 0),
            (100, 100),
        ));
        // Rewriting a row inside the selection clears it.
        assert!(DirtyTracker::should_clear_selection(
            sel,
            true,
            &DirtyResult::Partial(vec![(10, 0, 80)]),
            (false, false),
            (80, 80),
            (0, 0),
            (100, 100),
        ));
    }
}
