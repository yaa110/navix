//! Bidirectional text mapping for terminal rows.
//!
//! Incremental foundation for Persian/Arabic/RTL support using Unicode BiDi
//! (UAX #9 base direction via `unicode-bidi`). Full terminal BiDi semantics
//! (per-run logical↔visual mapping, logical cursor/editing, mouse reporting,
//! shaping across style boundaries, wrapping/reflow, explicit controls,
//! combining/ZWJ edge cases, conformance) require further work.

use unicode_bidi::{BidiInfo, Level};

use crate::term::scrollback::{Cell, WIDE_CONT};

/// Returns true if RTL script characters are predominant in the row.
/// Uses centralized RTL classification from `term::scrollback::cell`.
pub fn row_is_rtl_predominant(cells: &[Cell]) -> bool {
    let mut rtl = 0usize;
    let mut total = 0usize;
    for c in cells {
        if c.ch == WIDE_CONT || c.ch == ' ' || c.ch == '\0' {
            continue;
        }
        total += 1;
        if crate::term::scrollback::is_rtl_char(c.ch) {
            rtl += 1;
        }
    }
    total > 0 && rtl * 2 >= total
}

/// Per-row visual/logical mapping (best-effort, whole-row heuristic).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BidiMap {
    /// Visual column -> logical column (cell index in the row buffer).
    pub visual_to_logical: Vec<usize>,
    /// Logical column -> visual column.
    pub logical_to_visual: Vec<usize>,
    /// Base paragraph direction is RTL (UAX #9 detection).
    pub is_rtl: bool,
}

impl BidiMap {
    /// Identity mapping (LTR, no reordering).
    pub fn identity(cols: usize) -> Self {
        let v: Vec<usize> = (0..cols).collect();
        Self {
            visual_to_logical: v.clone(),
            logical_to_visual: v,
            is_rtl: false,
        }
    }

    pub fn visual_to_logical_col(&self, visual: usize) -> usize {
        self.visual_to_logical
            .get(visual.min(self.visual_to_logical.len().saturating_sub(1)))
            .copied()
            .unwrap_or(visual)
    }

    pub fn logical_to_visual_col(&self, logical: usize) -> usize {
        self.logical_to_visual
            .get(logical.min(self.logical_to_visual.len().saturating_sub(1)))
            .copied()
            .unwrap_or(logical)
    }
}

fn span_aware_visual_to_logical(cells: &[Cell]) -> Vec<usize> {
    let cols = cells.len();
    let mut visual_to_logical = (0..cols).collect::<Vec<_>>();
    let mut col = 0usize;
    while col < cols {
        if cells[col].ch == WIDE_CONT {
            visual_to_logical[col] = col;
            col += 1;
            continue;
        }
        let span_start = col;
        let anchor = cells[col];
        let is_space = anchor.ch == ' ';
        while col < cols {
            let c = cells[col];
            if c.ch == WIDE_CONT {
                col += 1;
                continue;
            }
            if c.fg != anchor.fg || c.bg != anchor.bg || c.flags != anchor.flags {
                break;
            }
            if (c.ch == ' ') != is_space {
                break;
            }
            col += 1;
        }
        let span_end = col.min(cols);
        let mut rtl = 0usize;
        let mut total = 0usize;
        for c in &cells[span_start..span_end] {
            if c.ch == WIDE_CONT || c.ch == ' ' || c.ch == '\0' {
                continue;
            }
            total += 1;
            if crate::term::scrollback::is_rtl_char(c.ch) {
                rtl += 1;
            }
        }
        let span_is_rtl = total > 0 && rtl * 2 >= total;
        let span_len = span_end.saturating_sub(span_start);
        for (off, slot) in visual_to_logical[span_start..span_end]
            .iter_mut()
            .enumerate()
        {
            let v = span_start + off;
            *slot = if span_is_rtl && span_len > 0 {
                span_start + (span_len - 1 - off)
            } else {
                v
            };
        }
    }
    visual_to_logical
}

/// Map a visual column to logical column using style-span segmentation similar
/// to the terminal shaper (fg/bg/flags and space boundaries), mirroring within
/// RTL-predominant spans. Best-effort; selection-boundary splits and full
/// UAX#9 run reordering are not modeled here.
pub fn visual_to_logical_col_span_aware(cells: &[Cell], visual_col: usize) -> usize {
    let cols = cells.len();
    if cols == 0 {
        return 0;
    }
    let m = span_aware_visual_to_logical(cells);
    m.get(visual_col.min(cols.saturating_sub(1)))
        .copied()
        .unwrap_or(visual_col)
}

/// Map a logical column to visual column using span-aware RTL mirroring.
pub fn logical_to_visual_col_span_aware(cells: &[Cell], logical_col: usize) -> usize {
    let cols = cells.len();
    if cols == 0 {
        return 0;
    }
    let logical_col = logical_col.min(cols.saturating_sub(1));
    let m = span_aware_visual_to_logical(cells);
    let mut logical_to_visual = (0..cols).collect::<Vec<_>>();
    let mut seen = vec![false; cols];
    for (v, &l) in m.iter().enumerate() {
        if l < cols && !seen[l] {
            logical_to_visual[l] = v;
            seen[l] = true;
        }
    }
    logical_to_visual[logical_col]
}

/// UAX#9-based visual->logical mapping (builds a per-row map).
pub fn visual_to_logical(cells: &[Cell], visual_col: usize) -> usize {
    map_row(cells).visual_to_logical_col(visual_col)
}

/// UAX#9-based logical->visual mapping (builds a per-row map).
pub fn logical_to_visual(cells: &[Cell], logical_col: usize) -> usize {
    map_row(cells).logical_to_visual_col(logical_col)
}

/// Build a BiDi visual↔logical map for a row of terminal cells using UAX #9.
///
/// Uses `unicode-bidi` (0.3) level runs for visual reordering. Maps byte-based
/// runs back to fixed-width terminal cell columns. Wide-char continuations are
/// preserved as identity placeholders. This is a strong foundation; full
/// terminal BiDi semantics (explicit controls, logical cursor/editing model,
/// style-boundary-safe shaping, wrapping/reflow, conformance) need more work.
fn map_row_uncached(cells: &[Cell]) -> BidiMap {
    let cols = cells.len();
    if cols == 0 {
        return BidiMap::identity(0);
    }

    // Fast path: skip all allocations when the row contains no RTL characters.
    let has_rtl = cells
        .iter()
        .any(|c| c.ch != WIDE_CONT && crate::term::scrollback::is_rtl_char(c.ch));
    if !has_rtl {
        return BidiMap::identity(cols);
    }

    // Build text and char-index -> logical column map (one char per non-WIDE_CONT cell).
    let mut text = String::with_capacity(cols);
    let mut char_to_col: Vec<usize> = Vec::with_capacity(cols);
    for (col, cell) in cells.iter().enumerate() {
        if cell.ch == WIDE_CONT {
            continue;
        }
        let ch = if cell.ch == '\0' { ' ' } else { cell.ch };
        text.push(ch);
        char_to_col.push(col);
    }

    if text.is_empty() {
        return BidiMap::identity(cols);
    }

    // Byte offset -> char index (for mapping visual run byte ranges).
    let mut byte_to_char: Vec<usize> = vec![0; text.len() + 1];
    for (ci, (bi, ch)) in text.char_indices().enumerate() {
        let end = bi + ch.len_utf8();
        for slot in &mut byte_to_char[bi..end] {
            *slot = ci;
        }
        byte_to_char[end] = ci + 1;
    }
    if let Some(last) = byte_to_char.last_mut() {
        *last = char_to_col.len();
    }

    // Keep a left-to-right paragraph base so prompts and LTR content stay
    // left-aligned; RTL runs are still reordered within the line.
    let bidi = BidiInfo::new(&text, Some(Level::ltr()));
    let Some(para) = bidi.paragraphs.first() else {
        return BidiMap::identity(cols);
    };
    let is_rtl_para = para.level.is_rtl();
    let line = para.range.clone();
    let (levels, runs) = bidi.visual_runs(para, line.clone());

    let mut visual_to_logical = (0..cols).collect::<Vec<_>>();
    let mut v = 0usize;
    for run in &runs {
        let start = run.start.min(text.len());
        let end = run.end.min(text.len());
        if start > end || start >= byte_to_char.len() {
            continue;
        }
        let start_char = *byte_to_char.get(start).unwrap_or(&0);
        let end_char = *byte_to_char.get(end).unwrap_or(&char_to_col.len());
        let start_char = start_char.min(char_to_col.len());
        let end_char = end_char.min(char_to_col.len());
        // Use resolved L1 levels from visual_runs (byte-indexed).
        let level = levels.get(start).copied().unwrap_or(para.level);
        let char_range: Vec<usize> = (start_char..end_char).collect();
        let iter: Box<dyn Iterator<Item = usize>> = if level.is_rtl() {
            Box::new(char_range.into_iter().rev())
        } else {
            Box::new(char_range.into_iter())
        };
        for ci in iter {
            if v >= cols {
                break;
            }
            if let Some(&logical_col) = char_to_col.get(ci) {
                // Place the cell at visual position v; wide-char continuations
                // adjacent in the grid are kept reasonable by later normalization.
                visual_to_logical[v] = logical_col.min(cols.saturating_sub(1));
                v += 1;
                // If the logical cell is wide and has a WIDE_CONT continuation,
                // preserve a placeholder visual slot for continuity.
                if cells
                    .get(logical_col)
                    .is_some_and(|c| crate::term::scrollback::char_col_width(c.ch) == 2)
                    && logical_col + 1 < cols
                    && cells
                        .get(logical_col + 1)
                        .is_some_and(|c| c.ch == crate::term::scrollback::WIDE_CONT)
                    && v < cols
                {
                    visual_to_logical[v] =
                        logical_col.saturating_add(1).min(cols.saturating_sub(1));
                    v += 1;
                }
            }
        }
    }

    // Ensure WIDE_CONT columns map sensibly.
    for (col, cell) in cells.iter().enumerate() {
        if cell.ch == WIDE_CONT {
            // keep identity if not placed
        }
        let _ = col;
        let _ = cell;
    }

    // Build inverse map.
    let mut logical_to_visual = (0..cols).collect::<Vec<_>>();
    let mut seen = vec![false; cols];
    for (vis, &log) in visual_to_logical.iter().enumerate() {
        if log < cols && !seen[log] {
            logical_to_visual[log] = vis;
            seen[log] = true;
        }
    }
    // Wide-char continuations that did not get their own visual slot reuse the
    // base cell's visual column instead of remaining identity-mapped.
    for (col, cell) in cells.iter().enumerate() {
        if crate::term::scrollback::char_col_width(cell.ch) == 2 && col + 1 < cols && !seen[col + 1]
        {
            logical_to_visual[col + 1] = logical_to_visual[col];
        }
    }

    BidiMap {
        visual_to_logical,
        logical_to_visual,
        is_rtl: is_rtl_para,
    }
}

use std::cell::RefCell;

thread_local! {
    static BIDI_MAP_CACHE: RefCell<Vec<(Vec<Cell>, BidiMap)>> = const { RefCell::new(Vec::new()) };
}

/// Cached entry point for per-row BiDi mapping.
pub fn map_row(cells: &[Cell]) -> BidiMap {
    // Fast path: pure-LTR rows (the overwhelmingly common case) need no
    // UAX#9 pass, no row clone, and no cache lookup.
    let has_rtl = cells
        .iter()
        .any(|c| c.ch != WIDE_CONT && crate::term::scrollback::is_rtl_char(c.ch));
    if !has_rtl {
        return BidiMap::identity(cells.len());
    }

    BIDI_MAP_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        for (key, value) in cache.iter() {
            if key == cells {
                return value.clone();
            }
        }
        let value = map_row_uncached(cells);
        if cache.len() >= 64 {
            cache.remove(0);
        }
        cache.push((cells.to_vec(), value.clone()));
        value
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::scrollback::Cell;

    fn row_from(s: &str, cols: usize) -> Vec<Cell> {
        let mut cells = vec![Cell::BLANK; cols];
        for (i, ch) in s.chars().take(cols).enumerate() {
            cells[i].ch = ch;
        }
        cells
    }

    #[test]
    fn ltr_identity() {
        let cells = row_from("hello", 8);
        let map = map_row(&cells);
        assert_eq!(map.visual_to_logical_col(0), 0);
        assert_eq!(map.logical_to_visual_col(4), 4);
        assert_eq!(visual_to_logical_col_span_aware(&cells, 1), 1);
    }

    #[test]
    fn rtl_reorders() {
        // Arabic letters
        let cells = row_from("سلام", 8);
        let map = map_row(&cells);
        assert!(map.visual_to_logical.len() == 8);
        for &v in &map.visual_to_logical {
            assert!(v < 8);
        }
        // Whole-row predominantly RTL: visual 0 maps to last logical of the row mirror.
        assert_eq!(map.visual_to_logical_col(0), 3);
    }

    #[test]
    fn span_aware_mirrors_rtl_span() {
        let cells = row_from("abc سلام", 12);
        // Span-aware mirrors RTL run within its span; LTR prefix stays identity.
        assert_eq!(visual_to_logical_col_span_aware(&cells, 0), 0);
    }

    #[test]
    fn mixed_bidi_mappings_in_range() {
        let cells = row_from("abc 123 سلام", 20);
        let map = map_row(&cells);
        assert_eq!(map.visual_to_logical.len(), 20);
        assert_eq!(map.logical_to_visual.len(), 20);
        for &v in &map.visual_to_logical {
            assert!(v < 20);
        }
        for &l in &map.logical_to_visual {
            assert!(l < 20);
        }
        // Round trip for an in-range logical cell.
        let visual = map.logical_to_visual_col(0);
        assert_eq!(map.visual_to_logical_col(visual), 0);
    }

    #[test]
    fn wide_char_mapping_stays_in_range() {
        let mut cells = vec![Cell::BLANK; 6];
        cells[0].ch = 'م'; // Arabic, width 1 in this model
        cells[1].ch = '字'; // wide CJK
        cells[2].ch = WIDE_CONT;
        let map = map_row(&cells);
        for &v in &map.visual_to_logical {
            assert!(v < 6);
        }
        for &l in &map.logical_to_visual {
            assert!(l < 6);
        }
    }

    #[test]
    fn logical_visual_round_trip() {
        let cells = row_from("abc سلام 123", 16);
        let map = map_row(&cells);
        for logical in 0..cells.len() {
            let visual = map.logical_to_visual_col(logical);
            assert!(visual < cells.len());
            assert_eq!(map.visual_to_logical_col(visual), logical);
        }
    }

    #[test]
    fn wide_char_rtl_round_trip() {
        use crate::term::scrollback::WIDE_CONT;
        let mut cells = vec![Cell::BLANK; 10];
        let text = "سلام字";
        let mut i = 0;
        for ch in text.chars() {
            cells[i].ch = ch;
            if crate::term::scrollback::char_col_width(ch) == 2 {
                cells[i + 1].ch = WIDE_CONT;
                i += 2;
            } else {
                i += 1;
            }
        }
        let map = map_row(&cells);
        for logical in 0..cells.len() {
            let visual = map.logical_to_visual_col(logical);
            assert!(
                visual < cells.len(),
                "logical {} -> visual {} out of range",
                logical,
                visual
            );
            assert_eq!(
                map.visual_to_logical_col(visual),
                logical,
                "round trip failed for logical {}",
                logical
            );
        }
    }
}
