use std::sync::atomic::Ordering;

use crate::{
    gui::widgets::TextInput,
    term::{
        bidi,
        pty::{Selection, SelectionMode},
        scrollback::{Cell, ScrollbackBuffer, WIDE_CONT},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelixMode {
    Normal,
    Select,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HelixCursor {
    pub row: usize,
    pub visual_col: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HelixPending {
    None,
    Goto,
    FindChar { direction: i8, till: bool },
    TextObjectMode,
    TextObjectObject { around: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelixWordMotion {
    NextStart,
    End,
    PreviousStart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelixTextObject {
    Word { long: bool },
    Delimiter(char),
    Matching,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelixWordLabel {
    pub label: String,
    pub row: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub visual_col: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HelixSearchSnapshot {
    pub selection: Selection,
    pub cursor: HelixCursor,
}

#[derive(Clone, Debug, Default)]
pub struct HelixSearchState {
    pub open: bool,
    pub input: TextInput,
    pub case_sensitive: bool,
    pub matches: Vec<(usize, usize, usize)>,
    pub current: Option<usize>,
    pub pre_search: Option<HelixSearchSnapshot>,
    /// Top logical row of the visible viewport when this search opened.
    pub origin_viewport_start: usize,
}

/// Returns the initial match index for a search starting at the visible
/// viewport: first match at/after the viewport start, wrapping to the first
/// match overall when none exist below it.
pub(crate) fn first_match_index_from_viewport(
    matches: &[(usize, usize, usize)],
    viewport_start: usize,
) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let idx = matches.partition_point(|&(row, _, _)| row < viewport_start);
    Some(if idx < matches.len() { idx } else { 0 })
}

#[derive(Clone, Debug)]
pub struct HelixState {
    pub mode: HelixMode,
    pub cursor: HelixCursor,
    pub selection: Selection,
    pub pending: HelixPending,
    pub count: Option<usize>,
    pub labels: Vec<HelixWordLabel>,
    pub label_input: String,
    pub search: HelixSearchState,
    pub line_anchor_row: Option<usize>,
    pub last_first_row: usize,
    pub last_clear_gen: u64,
    pub last_cols: usize,
    pub last_scrollback_ptr: usize,
}

fn normalize_base_col(cells: &[Cell], col: usize) -> usize {
    if cells.is_empty() {
        return 0;
    }
    let mut col = col.min(cells.len() - 1);
    while col > 0 && cells[col].ch == WIDE_CONT {
        col -= 1;
    }
    col
}

impl HelixState {
    pub fn new(sb: &ScrollbackBuffer, row: usize, visual_col: usize) -> Self {
        let mut state = Self {
            mode: HelixMode::Normal,
            cursor: HelixCursor { row, visual_col },
            selection: Selection::new(),
            pending: HelixPending::None,
            count: None,
            labels: Vec::new(),
            label_input: String::new(),
            search: HelixSearchState::default(),
            line_anchor_row: None,
            last_first_row: sb.first_row(),
            last_clear_gen: sb.clear_gen(),
            last_cols: sb.cols(),
            last_scrollback_ptr: 0,
        };
        state.place_cursor(sb, row, visual_col, false);
        state
    }

    pub fn active_selection(&self) -> Option<Selection> {
        let sel = self.selection;
        sel.active.then_some(sel)
    }

    pub fn clear_pending(&mut self) {
        self.pending = HelixPending::None;
        self.count = None;
        self.labels.clear();
        self.label_input.clear();
    }

    pub fn clear_selection(&mut self) {
        self.selection.active = false;
        self.selection.mode = SelectionMode::Char;
        self.line_anchor_row = None;
        self.clear_pending();
    }

    pub fn place_cursor(
        &mut self,
        sb: &ScrollbackBuffer,
        row: usize,
        visual_col: usize,
        extend: bool,
    ) -> bool {
        let total = sb.len();
        if total == 0 {
            return false;
        }
        let row = row.min(total.saturating_sub(1));
        let cols = sb.cols();
        if cols == 0 {
            return false;
        }
        let Some(cells) = read_row(sb, row) else {
            return false;
        };
        let visual_col = clamp_visual_col(&cells, visual_col);
        let logical_col = visual_to_logical_col(&cells, visual_col);
        let changed = self.cursor != (HelixCursor { row, visual_col });
        self.cursor = HelixCursor { row, visual_col };
        if extend {
            self.selection.active = true;
            self.selection.extent_row = row;
            self.selection.extent_col = logical_col;
            self.selection.mode = SelectionMode::Char;
            self.line_anchor_row = None;
        } else {
            self.selection = Selection {
                active: true,
                anchor_row: row,
                anchor_col: logical_col,
                extent_row: row,
                extent_col: logical_col,
                mode: SelectionMode::Char,
            };
            self.line_anchor_row = None;
        }
        changed
    }

    pub fn set_range(
        &mut self,
        sb: &ScrollbackBuffer,
        anchor_row: usize,
        anchor_col: usize,
        extent_row: usize,
        extent_col: usize,
        mode: SelectionMode,
    ) -> bool {
        let total = sb.len();
        if total == 0 {
            return false;
        }
        let row = extent_row.min(total.saturating_sub(1));
        let cols = sb.cols();
        if cols == 0 {
            return false;
        }
        let Some(cells) = read_row(sb, row) else {
            return false;
        };
        let col = normalize_base_col(&cells, extent_col.min(cols.saturating_sub(1)));
        let anchor_cells = if anchor_row == row {
            Some(cells.as_slice())
        } else {
            None
        };
        let anchor_col = if let Some(anchor_cells) = anchor_cells {
            normalize_base_col(anchor_cells, anchor_col.min(cols.saturating_sub(1)))
        } else {
            anchor_col.min(cols.saturating_sub(1))
        };
        let visual_col = clamp_visual_col(&cells, logical_to_visual_col(&cells, col));
        self.cursor = HelixCursor { row, visual_col };
        self.selection = Selection {
            active: true,
            anchor_row: anchor_row.min(total.saturating_sub(1)),
            anchor_col,
            extent_row: row,
            extent_col: col,
            mode,
        };
        self.line_anchor_row = None;
        true
    }
}

fn read_row(sb: &ScrollbackBuffer, row: usize) -> Option<Vec<Cell>> {
    let cols = sb.cols();
    if cols == 0 || row >= sb.len() {
        return None;
    }
    let mut buf = vec![Cell::BLANK; cols];
    sb.read_row(row, &mut buf).map(|_| buf)
}

fn snap_visual_col(cells: &[Cell], visual_col: usize) -> usize {
    let cols = cells.len();
    if cols == 0 {
        return 0;
    }
    let visual_col = visual_col.min(cols - 1);
    let map = bidi::map_row(cells);
    let is_cont = |v: usize| {
        let logical = map.visual_to_logical_col(v).min(cols - 1);
        cells[logical].ch == WIDE_CONT
    };
    if !is_cont(visual_col) {
        return visual_col;
    }
    for dist in 1..cols {
        if visual_col >= dist && !is_cont(visual_col - dist) {
            return visual_col - dist;
        }
        if visual_col + dist < cols && !is_cont(visual_col + dist) {
            return visual_col + dist;
        }
    }
    visual_col
}

pub(crate) fn last_content_logical(cells: &[Cell]) -> Option<usize> {
    (0..cells.len()).rev().find(|&logical| {
        let cell = &cells[logical];
        cell.ch != WIDE_CONT && cell.ch != ' ' && cell.ch != '\0'
    })
}

fn line_selection_end_col(cells: &[Cell]) -> usize {
    last_content_logical(cells).unwrap_or(0)
}

/// Upper logical column that should be highlighted for `row` in a Helix
/// selection. Line selections and non-final rows of multi-line selections stop
/// at the last content cell instead of painting trailing terminal padding;
/// `None` means the selection's own end column already bounds the row.
pub(crate) fn selection_row_clip_end(
    selection: &Selection,
    row: usize,
    cells: &[Cell],
) -> Option<usize> {
    if !selection.active {
        return None;
    }
    let (sr, _, er, _) = selection.normalized();
    if row < sr || row > er {
        return None;
    }
    if selection.mode == SelectionMode::Line || (sr < er && row < er) {
        Some(last_content_logical(cells).unwrap_or(0))
    } else {
        None
    }
}

fn row_max_valid_visual(cells: &[Cell]) -> usize {
    let Some(logical) = last_content_logical(cells) else {
        // Empty rows have a single selectable cell: their first empty cell.
        return 0;
    };
    let base_visual = logical_to_visual_col(cells, logical);
    // Allow exactly one cell past the last content cell (the first empty cell
    // after the line); wide-character continuation slots are skipped.
    step_visual_col(cells, base_visual, 1).unwrap_or(base_visual)
}

fn clamp_visual_col(cells: &[Cell], visual_col: usize) -> usize {
    let max_valid = row_max_valid_visual(cells);
    snap_visual_col(cells, visual_col.min(max_valid))
}

fn visual_to_logical_col(cells: &[Cell], visual_col: usize) -> usize {
    let cols = cells.len();
    if cols == 0 {
        return 0;
    }
    let map = bidi::map_row(cells);
    let mut logical = map
        .visual_to_logical_col(visual_col.min(cols - 1))
        .min(cols - 1);
    if cells[logical].ch == WIDE_CONT && logical > 0 {
        logical -= 1;
    }
    logical
}

fn logical_to_visual_col(cells: &[Cell], logical_col: usize) -> usize {
    let cols = cells.len();
    if cols == 0 {
        return 0;
    }
    let map = bidi::map_row(cells);
    map.logical_to_visual_col(logical_col.min(cols - 1))
}

fn step_visual_col(cells: &[Cell], visual_col: usize, direction: i8) -> Option<usize> {
    let cols = cells.len();
    if cols == 0 || direction == 0 {
        return None;
    }
    let map = bidi::map_row(cells);
    let mut v = visual_col.min(cols - 1) as isize;
    loop {
        v += isize::from(direction);
        if v < 0 || v >= cols as isize {
            return None;
        }
        let logical = map.visual_to_logical_col(v as usize).min(cols - 1);
        if cells[logical].ch != WIDE_CONT {
            return Some(v as usize);
        }
    }
}

fn row_last_content_visual(cells: &[Cell]) -> usize {
    last_content_logical(cells)
        .map(|logical| logical_to_visual_col(cells, logical))
        .unwrap_or(0)
}

pub fn move_cursor_steps(
    sb: &ScrollbackBuffer,
    state: &mut HelixState,
    row_steps: isize,
    visual_steps: isize,
    repeat: usize,
) -> bool {
    let total = sb.len();
    if total == 0 || sb.cols() == 0 {
        return false;
    }
    let extend = state.mode == HelixMode::Select;
    let repeat = repeat.max(1);
    if row_steps != 0 {
        let total_i = i128::try_from(total).unwrap_or(i128::MAX);
        let current = i128::try_from(state.cursor.row).unwrap_or(0);
        let delta = i128::try_from(row_steps)
            .unwrap_or(0)
            .saturating_mul(i128::try_from(repeat).unwrap_or(i128::MAX));
        let target = (current + delta).clamp(0, (total_i - 1).max(0));
        let row = usize::try_from(target).unwrap_or(0);
        return state.place_cursor(sb, row, state.cursor.visual_col, extend);
    }
    if visual_steps == 0 {
        return false;
    }
    let dir = visual_steps.signum() as i8;
    let mut row = state.cursor.row.min(total - 1);
    let mut visual = state.cursor.visual_col;
    let Some(mut cells) = read_row(sb, row) else {
        return false;
    };
    let mut changed = false;
    for _ in 0..repeat {
        if dir > 0 {
            let max_valid = row_max_valid_visual(&cells);
            match step_visual_col(&cells, visual, 1) {
                Some(next) if next <= max_valid => visual = next,
                _ if row + 1 < total => {
                    row += 1;
                    let Some(next_cells) = read_row(sb, row) else {
                        break;
                    };
                    cells = next_cells;
                    visual = 0;
                },
                _ => break,
            }
        } else {
            match step_visual_col(&cells, visual, -1) {
                Some(prev) => visual = prev,
                None if row > 0 => {
                    row -= 1;
                    let Some(prev_cells) = read_row(sb, row) else {
                        break;
                    };
                    cells = prev_cells;
                    visual = row_max_valid_visual(&cells);
                },
                None => break,
            }
        }
        changed = true;
    }
    if changed {
        state.place_cursor(sb, row, visual, extend)
    } else {
        false
    }
}

/// Scrolls the viewport by half a visible page and advances the cursor by the
/// same number of rows (clamped at scrollback boundaries). Select mode extends
/// from the existing anchor.
pub fn page_scroll(
    sb: &ScrollbackBuffer,
    state: &mut HelixState,
    forward: bool,
    repeat: usize,
) -> bool {
    let total = sb.len();
    let visible = sb.alt_rows.load(Ordering::Acquire);
    if total == 0 || visible == 0 || sb.cols() == 0 {
        return false;
    }
    let steps = (visible / 2).max(1).saturating_mul(repeat.max(1));
    let max_reader = total.saturating_sub(visible);
    let reader = sb
        .reader
        .load(Ordering::Acquire)
        .clamp(0, i64::try_from(max_reader).unwrap_or(i64::MAX)) as usize;
    let new_reader = if forward {
        reader.saturating_sub(steps)
    } else {
        reader.saturating_add(steps).min(max_reader)
    };
    let reader_changed = new_reader != reader;
    if reader_changed {
        sb.reader.store(new_reader as i64, Ordering::Release);
    }

    let current_row = state.cursor.row.min(total - 1);
    let target_row = if forward {
        current_row.saturating_add(steps).min(total - 1)
    } else {
        current_row.saturating_sub(steps)
    };
    let cursor_changed = state.place_cursor(
        sb,
        target_row,
        state.cursor.visual_col,
        state.mode == HelixMode::Select,
    );
    reader_changed || cursor_changed
}

/// Keeps the Helix cursor at the same visual viewport offset after an external
/// scroll (mouse wheel). If the cursor was already off-screen, it is clamped
/// into the new viewport before applying the scroll delta.
pub fn keep_cursor_with_viewport_scroll(
    sb: &ScrollbackBuffer,
    state: &mut HelixState,
    previous_viewport_start: usize,
) -> bool {
    let total = sb.len();
    let visible = sb.alt_rows.load(Ordering::Acquire);
    let cols = sb.cols();
    if total == 0 || visible == 0 || cols == 0 {
        return false;
    }
    let max_reader = total.saturating_sub(visible);
    let reader = sb
        .reader
        .load(Ordering::Acquire)
        .clamp(0, i64::try_from(max_reader).unwrap_or(i64::MAX)) as usize;
    let viewport_start = max_reader.saturating_sub(reader);
    let current_row = state.cursor.row.min(total - 1);
    let previous_start = previous_viewport_start.min(max_reader);
    let offset = (current_row as isize - previous_start as isize)
        .clamp(0, visible.saturating_sub(1) as isize);
    let target_row =
        (viewport_start as isize + offset).clamp(0, total.saturating_sub(1) as isize) as usize;
    if target_row == current_row {
        return false;
    }
    state.place_cursor(
        sb,
        target_row,
        state.cursor.visual_col,
        state.mode == HelixMode::Select,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Space,
    Word,
    Punct,
}

fn char_class(ch: char, long: bool) -> CharClass {
    if ch == ' ' || ch == '\0' || ch.is_whitespace() || ch.is_control() {
        CharClass::Space
    } else if long || ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

fn visual_char(cells: &[Cell], visual_col: usize) -> Option<(char, usize, usize)> {
    let cols = cells.len();
    if cols == 0 {
        return None;
    }
    let vc = visual_col.min(cols - 1);
    let logical = visual_to_logical_col(cells, vc);
    let cell = cells.get(logical)?;
    if cell.ch == WIDE_CONT {
        return None;
    }
    let width = usize::from(
        logical + 1 < cols
            && cells
                .get(logical + 1)
                .is_some_and(|next| next.ch == WIDE_CONT),
    ) + 1;
    Some((cell.ch, logical, width))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VisualCell {
    row: usize,
    visual: usize,
    logical: usize,
    ch: char,
}

impl VisualCell {
    fn coord(self) -> (usize, usize) {
        (self.row, self.visual)
    }
}

struct LogicalLine {
    start_row: usize,
    end_row: usize,
    cells: Vec<VisualCell>,
}

fn logical_line_cells(sb: &ScrollbackBuffer, row: usize) -> Option<LogicalLine> {
    let total = sb.len();
    if total == 0 || sb.cols() == 0 {
        return None;
    }
    let row = row.min(total - 1);
    let mut start = row;
    while start > 0 && sb.is_wrapped(start) {
        start -= 1;
    }
    let mut end = start;
    while end + 1 < total && sb.is_wrapped(end + 1) {
        end += 1;
    }
    let mut cells = Vec::with_capacity((end - start + 1) * sb.cols());
    for r in start..=end {
        let Some(row_cells) = read_row(sb, r) else {
            continue;
        };
        let mut visual = Some(0usize);
        while let Some(v) = visual {
            if let Some((ch, logical, _)) = visual_char(&row_cells, v) {
                cells.push(VisualCell {
                    row: r,
                    visual: v,
                    logical,
                    ch,
                });
            }
            visual = step_visual_col(&row_cells, v, 1);
        }
    }
    Some(LogicalLine {
        start_row: start,
        end_row: end,
        cells,
    })
}

fn cursor_index_in_line(cells: &[VisualCell], row: usize, visual: usize) -> Option<usize> {
    cells
        .iter()
        .position(|cell| cell.row == row && cell.visual == visual)
        .or_else(|| {
            cells
                .iter()
                .enumerate()
                .filter(|(_, cell)| cell.row == row && cell.visual <= visual)
                .map(|(i, _)| i)
                .next_back()
        })
        .or_else(|| cells.iter().position(|cell| cell.row == row))
}

#[derive(Clone, Copy, Debug)]
struct WordToken {
    start: VisualCell,
    end: VisualCell,
    /// Last horizontal space before the next token on the same logical line.
    trailing_end: Option<VisualCell>,
    /// First cell immediately after the token on the same logical line.
    after_end: Option<VisualCell>,
}

struct WordLine {
    line: LogicalLine,
    tokens: Vec<WordToken>,
}

fn tokens_in_line(line: &LogicalLine, long: bool) -> Vec<WordToken> {
    let cells = &line.cells;
    let len = cells.len();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < len {
        while i < len && char_class(cells[i].ch, long) == CharClass::Space {
            i += 1;
        }
        if i >= len {
            break;
        }
        let class = char_class(cells[i].ch, long);
        let start_idx = i;
        while i + 1 < len && char_class(cells[i + 1].ch, long) == class {
            i += 1;
        }
        let end_idx = i;
        let after_end = cells.get(end_idx + 1).copied();
        let mut next = end_idx + 1;
        while next < len && char_class(cells[next].ch, long) == CharClass::Space {
            next += 1;
        }
        let trailing_end = (next < len && next > end_idx + 1).then_some(cells[next - 1]);
        tokens.push(WordToken {
            start: cells[start_idx],
            end: cells[end_idx],
            trailing_end,
            after_end,
        });
        i = next;
    }
    tokens
}

fn load_word_line(sb: &ScrollbackBuffer, row: usize, long: bool) -> Option<WordLine> {
    let line = logical_line_cells(sb, row)?;
    let tokens = tokens_in_line(&line, long);
    Some(WordLine { line, tokens })
}

fn token_containing(tokens: &[WordToken], cell: VisualCell) -> Option<usize> {
    let coord = cell.coord();
    tokens
        .iter()
        .position(|token| token.start.coord() <= coord && coord <= token.end.coord())
}

#[derive(Clone, Copy)]
struct WordRange {
    anchor: VisualCell,
    extent: VisualCell,
}

fn forward_word_range(
    sb: &ScrollbackBuffer,
    cursor: HelixCursor,
    motion: HelixWordMotion,
    repeat: usize,
    long: bool,
) -> Option<WordRange> {
    let total = sb.len();
    let cols = sb.cols();
    if total == 0 || cols == 0 {
        return None;
    }
    let start_row = cursor.row.min(total - 1);
    let start_visual = cursor.visual_col.min(cols - 1);
    let mut remaining = repeat.max(1);
    let mut last_result = None;
    let mut previous: Option<(WordToken, usize, VisualCell)> = None;
    let mut scan_row = start_row;
    let mut first_line = true;

    loop {
        let word_line = load_word_line(sb, scan_row, long)?;
        let line_first = word_line.line.cells.first().copied();
        let tokens = &word_line.tokens;
        let mut start_pos = 0usize;
        let mut initial_cursor = None;
        let mut cursor_idx = None;
        let mut cursor_was_space = false;
        let mut skipped_current_token = false;

        if first_line {
            let ci = cursor_index_in_line(&word_line.line.cells, start_row, start_visual)?;
            let cursor_cell = word_line.line.cells[ci];
            cursor_idx = Some(ci);
            initial_cursor = Some(cursor_cell);
            cursor_was_space = char_class(cursor_cell.ch, long) == CharClass::Space;
            if !cursor_was_space {
                let pos = token_containing(tokens, cursor_cell)?;
                let token = tokens[pos];
                // At the end of the token (including a single-cell token,
                // where start == end) advance to the next token instead of
                // selecting the same cell forever.
                if cursor_cell.coord() == token.end.coord() {
                    start_pos = pos + 1;
                    skipped_current_token = true;
                } else {
                    start_pos = pos;
                }
            } else {
                start_pos = tokens
                    .iter()
                    .position(|token| token.start.coord() > cursor_cell.coord())
                    .unwrap_or(tokens.len());
            }
        }

        for (pos, token) in tokens.iter().enumerate().skip(start_pos) {
            let is_first_candidate = first_line && pos == start_pos;
            let anchor = if is_first_candidate && !cursor_was_space && !skipped_current_token {
                initial_cursor.unwrap_or(token.start)
            } else if is_first_candidate && motion == HelixWordMotion::End {
                if cursor_was_space {
                    initial_cursor.unwrap_or(token.start)
                } else {
                    word_line
                        .line
                        .cells
                        .get(cursor_idx.unwrap_or(0) + 1)
                        .copied()
                        .unwrap_or(token.start)
                }
            } else {
                match motion {
                    HelixWordMotion::End => {
                        if let Some((prev_token, prev_line_start, _)) = previous
                            && prev_line_start == word_line.line.start_row
                        {
                            prev_token.after_end.unwrap_or(token.start)
                        } else {
                            line_first.unwrap_or(token.start)
                        }
                    },
                    _ => token.start,
                }
            };
            let extent = match motion {
                HelixWordMotion::NextStart => token.trailing_end.unwrap_or(token.end),
                HelixWordMotion::End => token.end,
                HelixWordMotion::PreviousStart => return None,
            };
            let result = WordRange { anchor, extent };
            last_result = Some(result);
            remaining -= 1;
            if remaining == 0 {
                return last_result;
            }
            previous = Some((
                *token,
                word_line.line.start_row,
                line_first.unwrap_or(token.start),
            ));
        }

        if word_line.line.end_row + 1 >= total {
            break;
        }
        scan_row = word_line.line.end_row + 1;
        first_line = false;
    }
    last_result
}

fn backward_word_range(
    sb: &ScrollbackBuffer,
    cursor: HelixCursor,
    repeat: usize,
    long: bool,
) -> Option<WordRange> {
    let total = sb.len();
    let cols = sb.cols();
    if total == 0 || cols == 0 {
        return None;
    }
    let start_row = cursor.row.min(total - 1);
    let start_visual = cursor.visual_col.min(cols - 1);
    let mut remaining = repeat.max(1);
    let mut last_result = None;
    let mut scan_row = start_row;
    let mut first_line = true;

    loop {
        let word_line = load_word_line(sb, scan_row, long)?;
        let tokens = &word_line.tokens;
        let scan_end = if first_line {
            let ci = cursor_index_in_line(&word_line.line.cells, start_row, start_visual)?;
            let cursor_cell = word_line.line.cells[ci];
            if char_class(cursor_cell.ch, long) == CharClass::Space {
                tokens
                    .iter()
                    .rposition(|token| token.end.coord() < cursor_cell.coord())
            } else {
                let pos = token_containing(tokens, cursor_cell)?;
                let token = tokens[pos];
                // At the start of the token (including a single-cell token)
                // move to the previous token instead of getting stuck.
                let at_token_start = cursor_cell.coord() == token.start.coord();
                if at_token_start {
                    pos.checked_sub(1)
                } else {
                    Some(pos)
                }
            }
        } else {
            tokens.len().checked_sub(1)
        };

        if let Some(scan_end) = scan_end {
            for token in tokens[..=scan_end].iter().rev() {
                let result = WordRange {
                    anchor: token.end,
                    extent: token.start,
                };
                last_result = Some(result);
                remaining -= 1;
                if remaining == 0 {
                    return last_result;
                }
            }
        }

        if word_line.line.start_row == 0 {
            break;
        }
        scan_row = word_line.line.start_row - 1;
        first_line = false;
    }
    last_result
}

pub fn move_word(
    sb: &ScrollbackBuffer,
    state: &mut HelixState,
    motion: HelixWordMotion,
    repeat: usize,
) -> bool {
    move_word_inner(sb, state, motion, repeat, false)
}

pub fn move_word_long(
    sb: &ScrollbackBuffer,
    state: &mut HelixState,
    motion: HelixWordMotion,
    repeat: usize,
) -> bool {
    move_word_inner(sb, state, motion, repeat, true)
}

fn move_word_inner(
    sb: &ScrollbackBuffer,
    state: &mut HelixState,
    motion: HelixWordMotion,
    repeat: usize,
    long: bool,
) -> bool {
    let range = match motion {
        HelixWordMotion::NextStart | HelixWordMotion::End => {
            forward_word_range(sb, state.cursor, motion, repeat, long)
        },
        HelixWordMotion::PreviousStart => backward_word_range(sb, state.cursor, repeat, long),
    };
    let Some(range) = range else {
        return false;
    };
    if state.mode == HelixMode::Select {
        return state.place_cursor(sb, range.extent.row, range.extent.visual, true);
    }
    state.set_range(
        sb,
        range.anchor.row,
        range.anchor.logical,
        range.extent.row,
        range.extent.logical,
        SelectionMode::Char,
    )
}

pub fn goto_row_boundary(sb: &ScrollbackBuffer, state: &mut HelixState, end: bool) -> bool {
    if sb.len() == 0 || sb.cols() == 0 {
        return false;
    }
    let extend = state.mode == HelixMode::Select;
    let row = state.cursor.row;
    let Some(cells) = read_row(sb, row) else {
        return false;
    };
    let visual = if end {
        row_last_content_visual(&cells)
    } else {
        0
    };
    state.place_cursor(sb, row, visual, extend)
}

pub fn goto_scroll_boundary(sb: &ScrollbackBuffer, state: &mut HelixState, end: bool) -> bool {
    if sb.len() == 0 || sb.cols() == 0 {
        return false;
    }
    let extend = state.mode == HelixMode::Select;
    let row = if end { sb.len().saturating_sub(1) } else { 0 };
    let Some(cells) = read_row(sb, row) else {
        return false;
    };
    let visual = if end {
        row_last_content_visual(&cells)
    } else {
        0
    };
    state.place_cursor(sb, row, visual, extend)
}

/// Repeats the `x` line-selection command `repeat` times, growing the line
/// selection without re-reading each intermediate row.
pub fn select_lines(sb: &ScrollbackBuffer, state: &mut HelixState, repeat: usize) -> bool {
    let total = sb.len();
    let cols = sb.cols();
    if total == 0 || cols == 0 {
        return false;
    }
    let repeat = repeat.max(1);
    let current_row = state.cursor.row.min(total - 1);
    let (start_row, end_row) = if state.selection.active {
        let (sr, sc, er, ec) = state.selection.normalized();
        let line_mode = state.selection.mode == SelectionMode::Line;
        let covers_content = er < total
            && read_row(sb, er).is_some_and(|cells| {
                sc == 0 && ec >= line_selection_end_col(&cells) && (ec > 0 || sr < er || line_mode)
            });
        if line_mode || covers_content {
            // The touched lines are already completely selected: add the next
            // line (and any additional counted repeats) when available.
            (sr, er.saturating_add(repeat).min(total - 1))
        } else {
            // Expand partial selections to full line bounds across every
            // touched row, using remaining repeats to grow downward.
            (
                sr.min(current_row).min(total - 1),
                er.max(current_row)
                    .saturating_add(repeat.saturating_sub(1))
                    .min(total - 1),
            )
        }
    } else {
        (
            current_row,
            current_row
                .saturating_add(repeat.saturating_sub(1))
                .min(total - 1),
        )
    };
    let Some(cells) = read_row(sb, end_row) else {
        return false;
    };
    let visual = row_last_content_visual(&cells);
    let extent_col = line_selection_end_col(&cells);
    // Keep the anchor on the first selected row and grow the extent down.
    state.selection = Selection {
        active: true,
        anchor_row: start_row.min(end_row),
        anchor_col: 0,
        extent_row: end_row,
        extent_col,
        mode: SelectionMode::Line,
    };
    state.line_anchor_row = Some(start_row.min(end_row));
    state.cursor = HelixCursor {
        row: end_row,
        visual_col: visual,
    };
    state.clear_pending();
    true
}

pub fn select_all(sb: &ScrollbackBuffer, state: &mut HelixState) -> bool {
    let total = sb.len();
    let cols = sb.cols();
    if total == 0 || cols == 0 {
        return false;
    }
    let last_row = total - 1;
    let Some(cells) = read_row(sb, last_row) else {
        return false;
    };
    let visual = row_last_content_visual(&cells);
    state.selection = Selection {
        active: true,
        anchor_row: 0,
        anchor_col: 0,
        extent_row: last_row,
        extent_col: line_selection_end_col(&cells),
        mode: SelectionMode::Line,
    };
    state.cursor = HelixCursor {
        row: last_row,
        visual_col: visual,
    };
    state.line_anchor_row = None;
    true
}

/// Collapse the active selection onto the single cell where the cursor sits.
/// Keeps the current mode and leaves a one-cell selection at the cursor.
pub fn collapse_selection(sb: &ScrollbackBuffer, state: &mut HelixState) -> bool {
    if !state.selection.active || sb.len() == 0 || sb.cols() == 0 {
        return false;
    }
    let before = state.selection;
    let before_anchor = state.line_anchor_row;
    let row = state.cursor.row;
    let visual = state.cursor.visual_col;
    state.place_cursor(sb, row, visual, false);
    state.clear_pending();
    state.selection != before || state.line_anchor_row != before_anchor
}

/// Moves the Helix cursor to a clicked cell and collapses any range selection,
/// without entering a mouse drag-selection gesture.
pub fn move_cursor_to_click(
    sb: &ScrollbackBuffer,
    state: &mut HelixState,
    row: usize,
    visual_col: usize,
) -> bool {
    if sb.len() == 0 || sb.cols() == 0 {
        return false;
    }
    let before = state.selection;
    let before_anchor = state.line_anchor_row;
    let before_labels = !state.labels.is_empty() || !state.label_input.is_empty();
    state.place_cursor(sb, row, visual_col, false);
    state.clear_pending();
    state.labels.clear();
    state.label_input.clear();
    state.selection != before || state.line_anchor_row != before_anchor || before_labels
}

pub fn trim_selection(sb: &ScrollbackBuffer, state: &mut HelixState) -> bool {
    if !state.selection.active {
        return false;
    }
    let total = sb.len();
    let cols = sb.cols();
    if total == 0 || cols == 0 {
        return false;
    }
    let (sr, sc, er, ec) = state.selection.normalized();
    let sr = sr.min(total - 1);
    let er = er.min(total - 1);
    let sc = sc.min(cols - 1);
    let ec = ec.min(cols - 1);
    let is_space = |cell: &Cell| {
        cell.ch == ' '
            || cell.ch == '\0'
            || cell.ch == WIDE_CONT
            || cell.ch.is_whitespace()
            || cell.ch.is_control()
    };

    let mut first = None;
    'first: for row in sr..=er {
        let Some(cells) = read_row(sb, row) else {
            continue;
        };
        let start_col = if row == sr { sc } else { 0 };
        let end_col = if row == er { ec } else { cols - 1 };
        for (offset, cell) in cells[start_col..=end_col].iter().enumerate() {
            if !is_space(cell) {
                first = Some((row, start_col + offset));
                break 'first;
            }
        }
    }

    let mut last = None;
    'last: for row in (sr..=er).rev() {
        let Some(cells) = read_row(sb, row) else {
            continue;
        };
        let start_col = if row == sr { sc } else { 0 };
        let end_col = if row == er { ec } else { cols - 1 };
        for (offset, cell) in cells[start_col..=end_col].iter().enumerate().rev() {
            if !is_space(cell) {
                last = Some((row, start_col + offset));
                break 'last;
            }
        }
    }

    let (Some(first), Some(last)) = (first, last) else {
        return false;
    };
    let original = state.selection;
    let forward = original.anchor_row < original.extent_row
        || (original.anchor_row == original.extent_row
            && original.anchor_col <= original.extent_col);
    let (anchor, extent) = if forward {
        (first, last)
    } else {
        (last, first)
    };
    state.set_range(
        sb,
        anchor.0,
        anchor.1,
        extent.0,
        extent.1,
        SelectionMode::Char,
    )
}

pub fn find_char(
    sb: &ScrollbackBuffer,
    state: &mut HelixState,
    direction: i8,
    till: bool,
    target: char,
    repeat: usize,
) -> bool {
    let Some(cells) = read_row(sb, state.cursor.row) else {
        return false;
    };
    if cells.is_empty() {
        return false;
    }
    let extend = state.mode == HelixMode::Select;
    let initial_logical = visual_to_logical_col(&cells, state.cursor.visual_col);
    let anchor = if extend {
        (state.selection.anchor_row, state.selection.anchor_col)
    } else {
        (state.cursor.row, initial_logical)
    };
    let mut cur_visual = state.cursor.visual_col;
    let mut found_target = None;
    for _ in 0..repeat.max(1) {
        let mut probe = cur_visual;
        let mut found = None;
        while let Some(next) = step_visual_col(&cells, probe, direction.signum()) {
            probe = next;
            if let Some((ch, _, _)) = visual_char(&cells, probe)
                && ch == target
            {
                found = Some(probe);
                break;
            }
        }
        let Some(target_visual) = found else {
            break;
        };
        cur_visual = target_visual;
        found_target = Some(target_visual);
    }
    let Some(target_visual) = found_target else {
        return false;
    };
    let extent_visual = if till {
        step_visual_col(&cells, target_visual, -direction.signum()).unwrap_or(target_visual)
    } else {
        target_visual
    };
    let row = state.cursor.row;
    let extent_col = visual_to_logical_col(&cells, extent_visual);
    state.selection = Selection {
        active: true,
        anchor_row: anchor.0,
        anchor_col: anchor.1,
        extent_row: row,
        extent_col,
        mode: SelectionMode::Char,
    };
    state.cursor = HelixCursor {
        row,
        visual_col: extent_visual,
    };
    state.line_anchor_row = None;
    true
}

fn word_bounds_at(cells: &[Cell], logical_col: usize, long: bool) -> Option<(usize, usize)> {
    let cols = cells.len();
    if cols == 0 {
        return None;
    }
    let mut col = logical_col.min(cols - 1);
    if cells[col].ch == WIDE_CONT && col > 0 {
        col -= 1;
    }
    let class = char_class(cells[col].ch, long);
    if class == CharClass::Space {
        return None;
    }
    let mut start = col;
    while start > 0 {
        let prev = start - 1;
        let base = if cells[prev].ch == WIDE_CONT {
            if prev == 0 {
                break;
            }
            prev - 1
        } else {
            prev
        };
        if char_class(cells[base].ch, long) != class {
            break;
        }
        start = base;
    }
    let mut end = col;
    while end + 1 < cols {
        let next = end + 1;
        if cells[next].ch == WIDE_CONT {
            end = next;
            continue;
        }
        if char_class(cells[next].ch, long) != class {
            break;
        }
        end = next;
    }
    Some((start, end))
}

fn find_pair_indices(
    cells: &[Cell],
    cursor: usize,
    open: char,
    close: char,
) -> Option<(usize, usize)> {
    let cols = cells.len();
    if cols == 0 {
        return None;
    }
    let cursor = cursor.min(cols - 1);
    if open == close {
        if matches!(open, '\'' | '"' | '`') {
            let mut start = None;
            let mut escaped = false;
            for (i, cell) in cells.iter().enumerate().take(cols) {
                let ch = cell.ch;
                if escaped {
                    escaped = false;
                    continue;
                }
                if ch == '\\' {
                    escaped = true;
                    continue;
                }
                if ch == open {
                    if let Some(s) = start {
                        if cursor >= s && cursor <= i {
                            return Some((s, i));
                        }
                        start = None;
                    } else {
                        start = Some(i);
                    }
                }
            }
            return None;
        }
        // Generic delimiters such as `/` in paths: pair the nearest delimiter
        // before the cursor with the next delimiter after it.
        if cells.get(cursor).is_some_and(|cell| cell.ch == open) {
            if let Some(prev) = (0..cursor).rev().find(|&i| cells[i].ch == open) {
                return Some((prev, cursor));
            }
            if let Some(next) = (cursor + 1..cols).find(|&i| cells[i].ch == open) {
                return Some((cursor, next));
            }
            return None;
        }
        let left = (0..=cursor).rev().find(|&i| cells[i].ch == open)?;
        let right = (left + 1..cols).find(|&i| cells[i].ch == open)?;
        return Some((left, right));
    }

    let mut stack = Vec::new();
    let mut enclosing = None;
    for i in 0..=cursor.min(cols - 1) {
        let ch = cells[i].ch;
        if ch == open {
            stack.push(i);
            if i == cursor {
                enclosing = Some(i);
            }
        } else if ch == close {
            if i == cursor {
                let start = stack.pop()?;
                return find_matching_close(cells, start, open, close).map(|e| (start, e));
            }
            stack.pop();
        }
    }
    let open_idx = enclosing.or_else(|| stack.last().copied())?;
    let close_idx = find_matching_close(cells, open_idx, open, close)?;
    (cursor <= close_idx).then_some((open_idx, close_idx))
}

fn find_matching_close(cells: &[Cell], open_idx: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, cell) in cells.iter().enumerate().skip(open_idx + 1) {
        if cell.ch == open {
            depth += 1;
        } else if cell.ch == close {
            if depth == 0 {
                return Some(idx);
            }
            depth -= 1;
        }
    }
    None
}

fn delimiter_pair(ch: char) -> (char, char) {
    match ch {
        '(' | ')' => ('(', ')'),
        '[' | ']' => ('[', ']'),
        '{' | '}' => ('{', '}'),
        '<' | '>' => ('<', '>'),
        '\'' => ('\'', '\''),
        '"' => ('"', '"'),
        '`' => ('`', '`'),
        other => (other, other),
    }
}

fn auto_enclosing_pair(cells: &[Cell], cursor: usize) -> Option<(usize, usize)> {
    let pairs = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>')];
    let mut stacks: Vec<(char, usize)> = Vec::new();
    let cursor = cursor.min(cells.len().saturating_sub(1));
    for (i, cell) in cells.iter().enumerate().take(cursor + 1) {
        for &(open, close) in &pairs {
            if cell.ch == open {
                stacks.push((close, i));
                break;
            }
            if cell.ch == close {
                if let Some(pos) = stacks.iter().rposition(|&(c, _)| c == close) {
                    stacks.remove(pos);
                }
                break;
            }
        }
    }
    if let Some(&(close, open_idx)) = stacks.last() {
        for (open, c) in pairs {
            if c == close {
                if let Some(close_idx) = find_matching_close(cells, open_idx, open, close)
                    && cursor <= close_idx
                {
                    return Some((open_idx, close_idx));
                }
                break;
            }
        }
    }
    for quote in ['\'', '"', '`'] {
        if let Some(pair) = find_pair_indices(cells, cursor, quote, quote) {
            return Some(pair);
        }
    }
    None
}

pub fn apply_text_object(
    sb: &ScrollbackBuffer,
    state: &mut HelixState,
    around: bool,
    object: HelixTextObject,
) -> bool {
    let row = state.cursor.row;
    let Some(cells) = read_row(sb, row) else {
        return false;
    };
    let cursor_col = visual_to_logical_col(&cells, state.cursor.visual_col);
    let (start, end) = match object {
        HelixTextObject::Word { long } => {
            let (mut s, mut e) = match word_bounds_at(&cells, cursor_col, long) {
                Some(bounds) => bounds,
                None => return false,
            };
            if around {
                while s > 0 && char_class(cells[s - 1].ch, long) == CharClass::Space {
                    s -= 1;
                }
                while e + 1 < cells.len() && char_class(cells[e + 1].ch, long) == CharClass::Space {
                    e += 1;
                }
            }
            (s, e)
        },
        HelixTextObject::Delimiter(ch) => {
            let (open, close) = delimiter_pair(ch);
            let Some((o, c)) = find_pair_indices(&cells, cursor_col, open, close) else {
                return false;
            };
            if around {
                (o, c)
            } else {
                if o + 1 > c.saturating_sub(1) {
                    return false;
                }
                (o + 1, c.saturating_sub(1))
            }
        },
        HelixTextObject::Matching => {
            let Some((o, c)) = auto_enclosing_pair(&cells, cursor_col) else {
                return false;
            };
            if around {
                (o, c)
            } else {
                if o + 1 > c.saturating_sub(1) {
                    return false;
                }
                (o + 1, c.saturating_sub(1))
            }
        },
    };
    state.set_range(sb, row, start, row, end, SelectionMode::Char)
}

pub fn build_word_labels(
    sb: &ScrollbackBuffer,
    viewport_start: usize,
    visible_rows: usize,
) -> Vec<HelixWordLabel> {
    let total = sb.len();
    let cols = sb.cols();
    if cols == 0 || visible_rows == 0 {
        return Vec::new();
    }
    let end = viewport_start.saturating_add(visible_rows).min(total);
    let mut labels = Vec::new();
    let mut label_idx = 0usize;
    for row in viewport_start..end {
        let Some(cells) = read_row(sb, row) else {
            continue;
        };
        let map = bidi::map_row(&cells);
        let mut col = 0usize;
        while col < cols && label_idx < 26 * 26 {
            if cells[col].ch == WIDE_CONT {
                col += 1;
                continue;
            }
            let class = char_class(cells[col].ch, false);
            if class == CharClass::Space {
                col += 1;
                continue;
            }
            let start = col;
            let mut end_col = col;
            let mut char_count = 0usize;
            while end_col < cols {
                let ch = cells[end_col].ch;
                if ch == WIDE_CONT {
                    end_col += 1;
                    continue;
                }
                if char_class(ch, false) != class {
                    break;
                }
                char_count += 1;
                end_col += 1;
            }
            let mut last = end_col.saturating_sub(1);
            while last > start && cells[last].ch == WIDE_CONT {
                last -= 1;
            }
            if class == CharClass::Word && char_count >= 2 {
                let first = b'a' + (label_idx / 26) as u8;
                let second = b'a' + (label_idx % 26) as u8;
                let label = String::from_utf8(vec![first, second]).unwrap_or_default();
                let visual_col = map.logical_to_visual_col(start);
                labels.push(HelixWordLabel {
                    label,
                    row,
                    start_col: start,
                    end_col: last,
                    visual_col,
                });
                label_idx += 1;
            }
            col = end_col.max(col + 1);
        }
    }
    labels
}

pub fn apply_word_label(
    sb: &ScrollbackBuffer,
    state: &mut HelixState,
    label: &HelixWordLabel,
) -> bool {
    state.set_range(
        sb,
        label.row,
        label.start_col,
        label.row,
        label.end_col,
        SelectionMode::Char,
    )
}

pub fn select_search_match(
    sb: &ScrollbackBuffer,
    state: &mut HelixState,
    row: usize,
    start_col: usize,
    end_col: usize,
) -> bool {
    state.set_range(sb, row, start_col, row, end_col, SelectionMode::Char)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(s: &str, cols: usize) -> Vec<Cell> {
        let mut cells = vec![Cell::BLANK; cols];
        for (i, ch) in s.chars().take(cols).enumerate() {
            cells[i].ch = ch;
        }
        cells
    }

    #[test]
    fn word_bounds_find_identifier() {
        let row = cells("let alpha_1 = x", 20);
        let (s, e) = word_bounds_at(&row, 7, false).unwrap();
        assert_eq!((s, e), (4, 10));
        let (s, e) = word_bounds_at(&row, 7, true).unwrap();
        assert_eq!((s, e), (4, 10));
    }

    #[test]
    fn pair_matching_selects_inside_and_around() {
        let row = cells("foo(bar[baz]) qux", 24);
        let (o, c) = find_pair_indices(&row, 8, '[', ']').unwrap();
        assert_eq!((o, c), (7, 11));
        let (o, c) = find_pair_indices(&row, 8, '(', ')').unwrap();
        assert_eq!((o, c), (3, 12));
        let (o, c) = auto_enclosing_pair(&row, 8).unwrap();
        assert_eq!((o, c), (7, 11));
    }

    #[test]
    fn page_scroll_moves_viewport_and_cursor_by_half_page() {
        let sb = ScrollbackBuffer::new(10, 20, 200);
        for _ in 0..60 {
            sb.push_blank(Cell::BLANK);
        }
        sb.reader.store(30, Ordering::Release);
        let mut state = HelixState::new(&sb, 12, 0);
        assert!(page_scroll(&sb, &mut state, true, 1));
        assert_eq!(sb.reader.load(Ordering::Acquire), 20);
        assert_eq!(state.cursor.row, 22);
        assert_eq!(state.selection.anchor_row, 22);
        assert_eq!(state.selection.extent_row, 22);

        state.mode = HelixMode::Select;
        assert!(page_scroll(&sb, &mut state, false, 1));
        assert_eq!(sb.reader.load(Ordering::Acquire), 30);
        assert_eq!(state.cursor.row, 12);
        assert_eq!(state.selection.anchor_row, 22);
        assert_eq!(state.selection.extent_row, 12);
    }

    #[test]
    fn mouse_viewport_scroll_keeps_cursor_visible_and_follows_viewport() {
        let sb = ScrollbackBuffer::new(10, 20, 200);
        for _ in 0..60 {
            sb.push_blank(Cell::BLANK);
        }
        // max_reader=40; reader=30 => viewport_start=10, cursor at row 12.
        sb.reader.store(30, Ordering::Release);
        let mut state = HelixState::new(&sb, 12, 0);
        // Scroll down 10 rows: reader=20 => viewport_start=20; cursor follows
        // to row 22, preserving its viewport offset.
        sb.reader.store(20, Ordering::Release);
        assert!(keep_cursor_with_viewport_scroll(&sb, &mut state, 10));
        assert_eq!(state.cursor.row, 22);
        assert_eq!(state.selection.anchor_row, 22);

        // Scroll back up: cursor follows upward again.
        sb.reader.store(30, Ordering::Release);
        assert!(keep_cursor_with_viewport_scroll(&sb, &mut state, 20));
        assert_eq!(state.cursor.row, 12);

        // Select mode extends the existing anchor while tracking the viewport.
        state.mode = HelixMode::Select;
        assert!(state.set_range(&sb, 12, 0, 12, 0, SelectionMode::Char));
        sb.reader.store(20, Ordering::Release);
        assert!(keep_cursor_with_viewport_scroll(&sb, &mut state, 10));
        assert_eq!(state.selection.anchor_row, 12);
        assert_eq!(state.selection.extent_row, 22);
        assert_eq!(state.cursor.row, 22);

        // An off-screen cursor is clamped into the new viewport.
        state.mode = HelixMode::Normal;
        assert!(state.place_cursor(&sb, 30, 0, false));
        sb.reader.store(30, Ordering::Release);
        // previous viewport_start=10, cursor row 30 is 20 rows below it =>
        // clamp to the last visible offset (19), then apply new start 20.
        sb.reader.store(20, Ordering::Release);
        assert!(keep_cursor_with_viewport_scroll(&sb, &mut state, 10));
        assert_eq!(state.cursor.row, 39);
        assert_eq!(state.selection.anchor_row, 39);
    }

    #[test]
    fn repeated_line_selection_grows_and_normalizes_wide_end() {
        let sb = ScrollbackBuffer::new(4, 2, 100);
        for _ in 0..6 {
            sb.push_blank(Cell::BLANK);
        }
        sb.with_row_mut(2, |cells| {
            cells[2].ch = '你';
            cells[3].ch = WIDE_CONT;
        })
        .unwrap();
        let mut state = HelixState::new(&sb, 1, 0);
        assert!(select_lines(&sb, &mut state, 2));
        assert_eq!(state.selection.anchor_row, 1);
        assert_eq!(state.selection.extent_row, 2);
        assert_eq!(state.selection.extent_col, 2);
        assert!(select_lines(&sb, &mut state, 1));
        assert_eq!(state.selection.extent_row, 3);
    }

    #[test]
    fn set_range_normalizes_wide_continuation_cursor() {
        let sb = ScrollbackBuffer::new(8, 2, 100);
        sb.push_blank(Cell::BLANK);
        sb.push_blank(Cell::BLANK);
        sb.with_row_mut(0, |cells| {
            cells[0].ch = '你';
            cells[1].ch = WIDE_CONT;
            cells[2].ch = 'a';
        })
        .unwrap();
        let mut state = HelixState::new(&sb, 0, 0);
        assert!(state.set_range(&sb, 0, 0, 0, 1, SelectionMode::Char));
        assert_eq!(state.selection.extent_col, 0);
        assert_eq!(state.cursor.visual_col, 0);
    }
    #[test]
    fn word_motion_continues_across_soft_wrap() {
        let sb = ScrollbackBuffer::new(4, 2, 100);
        sb.push_blank(Cell::BLANK);
        sb.push_blank(Cell::BLANK);
        sb.push_blank(Cell::BLANK);
        sb.with_row_mut(0, |cells| {
            for (i, ch) in "foob".chars().enumerate() {
                cells[i].ch = ch;
            }
        })
        .unwrap();
        sb.with_row_mut(1, |cells| {
            for (i, ch) in "ar".chars().enumerate() {
                cells[i].ch = ch;
            }
        })
        .unwrap();
        sb.set_wrapped(1, true);
        let mut state = HelixState::new(&sb, 0, 0);
        assert!(move_word(&sb, &mut state, HelixWordMotion::End, 1));
        assert_eq!(
            (state.selection.extent_row, state.selection.extent_col),
            (1, 1)
        );
        assert!(move_word(
            &sb,
            &mut state,
            HelixWordMotion::PreviousStart,
            1
        ));
        assert_eq!(
            state.cursor,
            HelixCursor {
                row: 0,
                visual_col: 0
            }
        );
    }

    #[test]
    fn word_bounds_do_not_include_preceding_wide_punctuation() {
        let sb = ScrollbackBuffer::new(8, 2, 100);
        sb.push_blank(Cell::BLANK);
        sb.push_blank(Cell::BLANK);
        sb.with_row_mut(0, |cells| {
            cells[0].ch = '，';
            cells[1].ch = WIDE_CONT;
            cells[2].ch = 'a';
            cells[3].ch = 'b';
        })
        .unwrap();
        let mut state = HelixState::new(&sb, 0, 2);
        assert!(apply_text_object(
            &sb,
            &mut state,
            false,
            HelixTextObject::Word { long: false }
        ));
        assert_eq!(state.selection.anchor_col, 2);
        assert_eq!(state.selection.extent_col, 3);
    }

    #[test]
    fn word_motion_selects_range_in_normal_and_extends_in_select() {
        let sb = ScrollbackBuffer::new(16, 2, 100);
        for _ in 0..3 {
            sb.push_blank(Cell::BLANK);
        }
        sb.with_row_mut(0, |cells| {
            for (i, ch) in "one two three".chars().enumerate() {
                cells[i].ch = ch;
            }
        })
        .unwrap();
        let mut state = HelixState::new(&sb, 0, 0);
        assert!(move_word(&sb, &mut state, HelixWordMotion::NextStart, 1));
        assert!(state.active_selection().is_some());
        assert_eq!(state.selection.anchor_col, 0);
        assert_eq!(state.selection.extent_col, 3);
        // Select mode extends from the existing anchor.
        let mut state = HelixState::new(&sb, 0, 0);
        state.mode = HelixMode::Select;
        assert!(move_word(&sb, &mut state, HelixWordMotion::End, 1));
        assert_eq!(state.selection.anchor_col, 0);
        assert_eq!(state.selection.extent_col, 2);
    }

    #[test]
    fn counted_word_motions_select_only_the_target_word() {
        let sb = ScrollbackBuffer::new(16, 2, 100);
        for _ in 0..3 {
            sb.push_blank(Cell::BLANK);
        }
        sb.with_row_mut(0, |cells| {
            for (i, ch) in "one two three".chars().enumerate() {
                cells[i].ch = ch;
            }
        })
        .unwrap();
        let mut state = HelixState::new(&sb, 0, 0);
        assert!(move_word(&sb, &mut state, HelixWordMotion::NextStart, 3));
        assert_eq!(state.selection.normalized(), (0, 8, 0, 12));
        let mut state = HelixState::new(&sb, 0, 0);
        assert!(move_word(&sb, &mut state, HelixWordMotion::End, 3));
        assert_eq!(state.selection.normalized(), (0, 7, 0, 12));
    }

    #[test]
    fn slash_text_object_finds_middle_path_segment() {
        let sb = ScrollbackBuffer::new(24, 2, 100);
        sb.push_blank(Cell::BLANK);
        sb.push_blank(Cell::BLANK);
        sb.with_row_mut(0, |cells| {
            for (i, ch) in "/usr/local/bin".chars().enumerate() {
                cells[i].ch = ch;
            }
        })
        .unwrap();
        let mut state = HelixState::new(&sb, 0, 6);
        assert!(apply_text_object(
            &sb,
            &mut state,
            false,
            HelixTextObject::Delimiter('/')
        ));
        assert_eq!(state.selection.anchor_col, 5);
        assert_eq!(state.selection.extent_col, 9);
    }

    #[test]
    fn single_cell_selection_is_still_an_active_selection() {
        let sb = ScrollbackBuffer::new(8, 2, 100);
        sb.push_blank(Cell::BLANK);
        sb.push_blank(Cell::BLANK);
        let state = HelixState::new(&sb, 0, 0);
        let sel = state.active_selection().expect("cursor char selection");
        assert_eq!(sel.anchor_col, 0);
        assert_eq!(sel.extent_col, 0);
    }

    #[test]
    fn word_labels_include_two_letter_words_but_skip_single_chars() {
        let sb = ScrollbackBuffer::new(24, 2, 100);
        sb.push_blank(Cell::BLANK);
        sb.push_blank(Cell::BLANK);
        sb.with_row_mut(0, |cells| {
            for (i, ch) in "a bc def".chars().enumerate() {
                cells[i].ch = ch;
            }
        })
        .unwrap();
        let labels = build_word_labels(&sb, 0, 2);
        let words: Vec<(String, usize, usize)> = labels
            .iter()
            .map(|l| (l.label.clone(), l.start_col, l.end_col))
            .collect();
        assert_eq!(labels.len(), 2);
        assert_eq!(words[0].1, 2);
        assert_eq!(words[0].2, 3);
        assert_eq!(words[1].1, 5);
        assert_eq!(words[1].2, 7);
    }

    #[test]
    fn horizontal_movement_stops_at_first_empty_cell_then_wraps_lines() {
        let sb = ScrollbackBuffer::new(8, 2, 100);
        sb.push_blank(Cell::BLANK);
        sb.push_blank(Cell::BLANK);
        sb.push_blank(Cell::BLANK);
        sb.with_row_mut(0, |cells| {
            for (i, ch) in "abc".chars().enumerate() {
                cells[i].ch = ch;
            }
        })
        .unwrap();
        sb.with_row_mut(1, |cells| {
            for (i, ch) in "xy".chars().enumerate() {
                cells[i].ch = ch;
            }
        })
        .unwrap();
        let mut state = HelixState::new(&sb, 0, 0);
        // move to end of content (col2), then first empty cell (col3), then next line
        assert!(move_cursor_steps(&sb, &mut state, 0, 1, 3));
        assert_eq!((state.cursor.row, state.cursor.visual_col), (0, 3));
        assert!(move_cursor_steps(&sb, &mut state, 0, 1, 1));
        assert_eq!((state.cursor.row, state.cursor.visual_col), (1, 0));
        // moving left from next line starts at the previous line's first empty cell
        assert!(move_cursor_steps(&sb, &mut state, 0, -1, 1));
        assert_eq!((state.cursor.row, state.cursor.visual_col), (0, 3));
        // moving down clamps to the target line's first empty cell (col2), not trailing cols
        let mut state = HelixState::new(&sb, 0, 3);
        assert!(move_cursor_steps(&sb, &mut state, 1, 0, 1));
        assert_eq!((state.cursor.row, state.cursor.visual_col), (1, 2));
    }

    #[test]
    fn empty_line_is_selectable_but_trailing_empty_cells_are_skipped() {
        let sb = ScrollbackBuffer::new(6, 2, 100);
        sb.push_blank(Cell::BLANK);
        sb.push_blank(Cell::BLANK);
        sb.with_row_mut(1, |cells| {
            cells[0].ch = 'z';
        })
        .unwrap();
        let mut state = HelixState::new(&sb, 0, 0);
        assert_eq!((state.cursor.row, state.cursor.visual_col), (0, 0));
        assert!(move_cursor_steps(&sb, &mut state, 0, 1, 1));
        assert_eq!((state.cursor.row, state.cursor.visual_col), (1, 0));
        assert!(move_cursor_steps(&sb, &mut state, 0, 1, 1));
        assert_eq!((state.cursor.row, state.cursor.visual_col), (1, 1));
        assert!(!move_cursor_steps(&sb, &mut state, 0, 1, 1));
        assert_eq!((state.cursor.row, state.cursor.visual_col), (1, 1));
        assert!(move_cursor_steps(&sb, &mut state, 0, -1, 1));
        assert!(move_cursor_steps(&sb, &mut state, 0, -1, 1));
        assert_eq!((state.cursor.row, state.cursor.visual_col), (0, 0));
    }

    #[test]
    fn search_initial_match_starts_at_visible_viewport_and_wraps() {
        let matches = [(2, 0, 1), (10, 0, 1), (12, 0, 1), (20, 0, 1)];
        assert_eq!(first_match_index_from_viewport(&matches, 0), Some(0));
        assert_eq!(first_match_index_from_viewport(&matches, 10), Some(1));
        assert_eq!(first_match_index_from_viewport(&matches, 11), Some(2));
        assert_eq!(first_match_index_from_viewport(&matches, 25), Some(0));
        assert_eq!(first_match_index_from_viewport(&[], 0), None);
    }

    #[test]
    fn line_selection_expands_existing_multiline_selection_on_escape() {
        let sb = ScrollbackBuffer::new(12, 2, 100);
        for _ in 0..6 {
            sb.push_blank(Cell::BLANK);
        }
        for row in 0..6 {
            sb.with_row_mut(row, |cells| {
                for (i, ch) in "abcd".chars().enumerate() {
                    cells[i].ch = ch;
                }
            })
            .unwrap();
        }
        let mut state = HelixState::new(&sb, 0, 0);
        state.mode = HelixMode::Select;
        assert!(state.place_cursor(&sb, 2, 1, true));
        state.mode = HelixMode::Normal;
        // x expands every partially touched line to full line bounds.
        assert!(select_lines(&sb, &mut state, 1));
        assert_eq!(state.selection.normalized(), (0, 0, 2, 3));
        assert_eq!(state.cursor.row, 2);
        assert_eq!(state.line_anchor_row, Some(0));
        // The next x grows the line selection by one more row.
        assert!(select_lines(&sb, &mut state, 1));
        assert_eq!(state.selection.normalized().2, 3);
    }

    #[test]
    fn trim_selection_removes_leading_and_trailing_whitespace() {
        let sb = ScrollbackBuffer::new(12, 2, 100);
        for _ in 0..3 {
            sb.push_blank(Cell::BLANK);
        }
        sb.with_row_mut(0, |cells| {
            for (i, ch) in "  ab".chars().enumerate() {
                cells[i].ch = ch;
            }
        })
        .unwrap();
        sb.with_row_mut(1, |cells| {
            for (i, ch) in "cd  ".chars().enumerate() {
                cells[i].ch = ch;
            }
        })
        .unwrap();
        let mut state = HelixState::new(&sb, 0, 0);
        assert!(state.set_range(&sb, 0, 0, 1, 11, SelectionMode::Char));
        assert!(trim_selection(&sb, &mut state));
        assert_eq!(state.selection.normalized(), (0, 2, 1, 1));
        assert_eq!(state.cursor.row, 1);
        assert_eq!(state.cursor.visual_col, 1);

        // Backward selections keep their direction; the cursor lands on the
        // trimmed leading edge.
        assert!(state.set_range(&sb, 1, 11, 0, 0, SelectionMode::Char));
        assert!(trim_selection(&sb, &mut state));
        assert_eq!(state.selection.anchor_row, 1);
        assert_eq!(state.selection.extent_row, 0);
        assert_eq!(state.cursor.row, 0);
        assert_eq!(state.cursor.visual_col, 2);
    }

    #[test]
    fn line_selection_grows_next_row_when_existing_selection_is_already_full_lines() {
        let sb = ScrollbackBuffer::new(12, 2, 100);
        for _ in 0..6 {
            sb.push_blank(Cell::BLANK);
        }
        for row in 0..6 {
            sb.with_row_mut(row, |cells| {
                for (i, ch) in "abcd".chars().enumerate() {
                    cells[i].ch = ch;
                }
            })
            .unwrap();
        }
        let mut state = HelixState::new(&sb, 0, 0);
        assert!(select_lines(&sb, &mut state, 2));
        assert_eq!(state.selection.normalized(), (0, 0, 1, 3));
        // Toggling select mode and back to normal clears the x anchor while
        // retaining the full-line selection.
        state.mode = HelixMode::Select;
        state.mode = HelixMode::Normal;
        state.line_anchor_row = None;
        assert!(select_lines(&sb, &mut state, 1));
        assert_eq!(state.selection.normalized(), (0, 0, 2, 3));
        assert_eq!(state.cursor.row, 2);
    }

    #[test]
    fn repeated_word_motions_advance_across_single_cell_punctuation() {
        let text = "213582738 0644  .rw-r--r--@  471 navid staff Makefile";
        let sb = ScrollbackBuffer::new(80, 2, 100);
        for _ in 0..2 {
            sb.push_blank(Cell::BLANK);
        }
        sb.with_row_mut(0, |cells| {
            for (i, ch) in text.chars().enumerate() {
                cells[i].ch = ch;
            }
        })
        .unwrap();

        // Repeated `w` must keep advancing through single-cell punctuation
        // tokens such as `.` and `-` and eventually reach the last token.
        let mut state = HelixState::new(&sb, 0, 0);
        let mut previous = state.cursor.visual_col;
        let mut steps = 0;
        while move_word(&sb, &mut state, HelixWordMotion::NextStart, 1) {
            assert!(state.cursor.visual_col > previous, "w stuck at {previous}");
            previous = state.cursor.visual_col;
            steps += 1;
            assert!(steps < 100, "w did not terminate");
        }
        assert_eq!(state.cursor.visual_col, text.len() - 1);

        // Repeated `e` must also progress through each token.
        let mut state = HelixState::new(&sb, 0, 0);
        let mut previous = state.cursor.visual_col;
        let mut steps = 0;
        while move_word(&sb, &mut state, HelixWordMotion::End, 1) {
            assert!(state.cursor.visual_col > previous, "e stuck at {previous}");
            previous = state.cursor.visual_col;
            steps += 1;
            assert!(steps < 100, "e did not terminate");
        }
        assert_eq!(state.cursor.visual_col, text.len() - 1);

        // Repeated `b` must keep moving backward through every token.
        let mut state = HelixState::new(&sb, 0, text.len() - 1);
        let mut previous = state.cursor.visual_col;
        let mut steps = 0;
        while move_word(&sb, &mut state, HelixWordMotion::PreviousStart, 1) {
            assert!(state.cursor.visual_col < previous, "b stuck at {previous}");
            previous = state.cursor.visual_col;
            steps += 1;
            assert!(steps < 100, "b did not terminate");
        }
        assert_eq!(state.cursor.visual_col, 0);
    }

    #[test]
    fn uppercase_word_motions_use_word_class() {
        let text = "foo.bar baz-qux  tail";
        let sb = ScrollbackBuffer::new(32, 2, 100);
        for _ in 0..2 {
            sb.push_blank(Cell::BLANK);
        }
        sb.with_row_mut(0, |cells| {
            for (i, ch) in text.chars().enumerate() {
                cells[i].ch = ch;
            }
        })
        .unwrap();
        // W: current WORD + trailing whitespace.
        let mut state = HelixState::new(&sb, 0, 0);
        assert!(move_word_long(
            &sb,
            &mut state,
            HelixWordMotion::NextStart,
            1
        ));
        assert_eq!(state.selection.normalized(), (0, 0, 0, 7));
        let mut state = HelixState::new(&sb, 0, 0);
        assert!(move_word_long(
            &sb,
            &mut state,
            HelixWordMotion::NextStart,
            2
        ));
        assert_eq!(state.selection.normalized(), (0, 8, 0, 16));

        // E: extend to WORD end (counted target starts after previous WORD).
        let mut state = HelixState::new(&sb, 0, 0);
        assert!(move_word_long(&sb, &mut state, HelixWordMotion::End, 1));
        assert_eq!(state.selection.normalized(), (0, 0, 0, 6));
        let mut state = HelixState::new(&sb, 0, 0);
        assert!(move_word_long(&sb, &mut state, HelixWordMotion::End, 2));
        assert_eq!(state.selection.normalized(), (0, 7, 0, 14));

        // B: backwards to previous WORD end/start.
        let mut state = HelixState::new(&sb, 0, 20);
        assert!(move_word_long(
            &sb,
            &mut state,
            HelixWordMotion::PreviousStart,
            2
        ));
        assert_eq!(state.selection.normalized(), (0, 8, 0, 14));
    }

    #[test]
    fn collapse_selection_keeps_only_cursor_cell() {
        let sb = ScrollbackBuffer::new(12, 2, 100);
        for _ in 0..2 {
            sb.push_blank(Cell::BLANK);
        }
        for row in 0..2 {
            sb.with_row_mut(row, |cells| {
                for (i, ch) in "abcdefgh".chars().enumerate() {
                    cells[i].ch = ch;
                }
            })
            .unwrap();
        }
        let mut state = HelixState::new(&sb, 0, 0);
        state.mode = HelixMode::Select;
        assert!(state.set_range(&sb, 0, 0, 1, 5, SelectionMode::Char));
        assert!(collapse_selection(&sb, &mut state));
        assert_eq!(state.selection.normalized(), (1, 5, 1, 5));
        assert_eq!(state.mode, HelixMode::Select);
        assert_eq!(state.line_anchor_row, None);
        // Already collapsed: no further change.
        assert!(!collapse_selection(&sb, &mut state));
    }

    #[test]
    fn clicking_moves_cursor_without_range_selection() {
        let sb = ScrollbackBuffer::new(12, 2, 100);
        for _ in 0..2 {
            sb.push_blank(Cell::BLANK);
        }
        for row in 0..2 {
            sb.with_row_mut(row, |cells| {
                for (i, ch) in "abcdefgh".chars().enumerate() {
                    cells[i].ch = ch;
                }
            })
            .unwrap();
        }
        let mut state = HelixState::new(&sb, 0, 0);
        state.mode = HelixMode::Select;
        assert!(state.set_range(&sb, 0, 0, 1, 5, SelectionMode::Char));
        assert!(move_cursor_to_click(&sb, &mut state, 1, 2));
        assert_eq!(state.cursor.row, 1);
        assert_eq!(state.cursor.visual_col, 2);
        assert_eq!(state.selection.normalized(), (1, 2, 1, 2));
        assert_eq!(state.mode, HelixMode::Select);
        assert!(!move_cursor_to_click(&sb, &mut state, 1, 2));
    }

    #[test]
    fn line_selection_stops_at_last_content_cell() {
        let sb = ScrollbackBuffer::new(20, 2, 100);
        for _ in 0..3 {
            sb.push_blank(Cell::BLANK);
        }
        for row in 0..3 {
            sb.with_row_mut(row, |cells| {
                for (i, ch) in "abc".chars().enumerate() {
                    cells[i].ch = ch;
                }
            })
            .unwrap();
        }
        let mut state = HelixState::new(&sb, 0, 2);
        assert!(select_lines(&sb, &mut state, 1));
        assert_eq!(state.selection.normalized(), (0, 0, 0, 2));
        assert_eq!(state.cursor.visual_col, 2);
        assert!(select_lines(&sb, &mut state, 1));
        assert_eq!(state.selection.normalized(), (0, 0, 1, 2));
    }

    #[test]
    fn trim_multiline_selection_clips_start_and_middle_rows_to_content() {
        let sb = ScrollbackBuffer::new(12, 2, 100);
        for _ in 0..3 {
            sb.push_blank(Cell::BLANK);
        }
        for (row, text) in ["  ab", "cd", "ef  "].into_iter().enumerate() {
            sb.with_row_mut(row, |cells| {
                for (i, ch) in text.chars().enumerate() {
                    cells[i].ch = ch;
                }
            })
            .unwrap();
        }
        let mut state = HelixState::new(&sb, 0, 0);
        assert!(state.set_range(&sb, 0, 0, 2, 11, SelectionMode::Char));
        assert!(trim_selection(&sb, &mut state));
        assert_eq!(state.selection.normalized(), (0, 2, 2, 1));

        let mut row = vec![Cell::BLANK; 12];
        sb.read_row(0, &mut row).unwrap();
        assert_eq!(selection_row_clip_end(&state.selection, 0, &row), Some(3));
        sb.read_row(1, &mut row).unwrap();
        assert_eq!(selection_row_clip_end(&state.selection, 1, &row), Some(1));
        sb.read_row(2, &mut row).unwrap();
        assert_eq!(selection_row_clip_end(&state.selection, 2, &row), None);
    }
}
