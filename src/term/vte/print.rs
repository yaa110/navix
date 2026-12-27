use crate::term::{
    scrollback::{self, Cell, MAX_CELL_SUFFIX, WIDE_CONT},
    vte::{
        handler::TermHandler,
        types::{MODE_GRAPHEME_CLUSTER, MODE_NEWLINE},
    },
};

#[inline]
fn can_join_prev_cell(
    base_cell: &Cell,
    extra_table: &[scrollback::CellExtra],
    c: char,
    is_ext: bool,
    grapheme_cluster: bool,
) -> (bool, bool) {
    if is_ext {
        // A skin tone modifier only joins an actual emoji base. Otherwise it is a
        // standalone 2-cell character and must not widen preceding text/prompts.
        if scrollback::is_skin_tone(c) && !scrollback::is_extended_pictographic(base_cell.ch) {
            return (false, false);
        }
        // Do not attach spacing marks or virama-like joiners to preceding
        // whitespace (such as a prompt trailing space): they begin a new
        // grapheme cluster and anchor their own base cell.
        if (scrollback::is_spacing_mark(c) || scrollback::is_virama(c))
            && base_cell.ch.is_whitespace()
        {
            return (false, false);
        }
        // Under Mode 2027 (grapheme clustering), VS16 (U+FE0F), Fitzpatrick
        // skin tone modifiers (U+1F3FB..=U+1F3FF), Combining Enclosing
        // Keycap (U+20E3), and spacing combining marks (Mc) promote a narrow
        // base to a 2-cell cluster. Virama-like joiners (some are also Mc)
        // remain 1 cell until a following consonant makes the conjunct wide.
        let widens = grapheme_cluster
            && ((c == '\u{FE0F}' && scrollback::vs16_widens(base_cell.ch))
                || c == '\u{20E3}'
                || scrollback::is_skin_tone(c)
                || (scrollback::is_spacing_mark(c) && !scrollback::is_virama(c)));
        return (true, widens);
    }
    if !grapheme_cluster || (c as u32) < 0x80 {
        return (false, false);
    }
    let extra = Cell::extra(extra_table, base_cell);
    // ZWJ continuation (e.g. 👨‍👩‍👧‍👦): if the previous cluster ends with
    // U+200D and still has suffix capacity, attach the following pictograph to
    // the same cell instead of advancing the cursor into extra columns.
    if let Some(ex) = extra
        && ex.suffix_len > 0
        && (ex.suffix_len as usize) < MAX_CELL_SUFFIX
        && ex.suffix[ex.suffix_len as usize - 1] == '\u{200D}'
    {
        return (true, true);
    }
    // Virama/coeng conjuncts: the consonant following a virama belongs to the
    // same grapheme cluster and caps the cluster at 2 cells.
    if scrollback::char_col_width(c) == 1
        && (scrollback::is_virama(base_cell.ch)
            || extra.is_some_and(|ex| {
                ex.suffix_len > 0
                    && (ex.suffix_len as usize) < MAX_CELL_SUFFIX
                    && scrollback::is_virama(ex.suffix[ex.suffix_len as usize - 1])
            }))
    {
        return (true, true);
    }
    // Regional Indicator pairs (flag emojis like 🇺🇸): join the second RI onto
    // the first 2-cell RI cluster.
    if scrollback::is_regional_indicator(c)
        && scrollback::is_regional_indicator(base_cell.ch)
        && extra.is_none_or(|ex| ex.suffix_len == 0)
    {
        return (true, false);
    }
    (false, false)
}

fn attach_extender(handler: &mut TermHandler, c: char) -> bool {
    let grapheme_cluster = handler.modes & MODE_GRAPHEME_CLUSTER != 0;
    if (c as u32) < 0x300 && !grapheme_cluster {
        return false;
    }
    let is_ext = scrollback::char_width_class(c) == 0;
    if !is_ext && (!grapheme_cluster || (c as u32) < 0x80) {
        return false;
    }
    if handler.grid.cursor.col > 0 && (handler.grid.is_alt || handler.grid.scrollback().len() > 0) {
        let prev_col = handler.grid.cursor.col - 1;
        if handler.grid.is_alt {
            let cols = handler.grid.alt.cols;
            let row_idx = handler.grid.cursor.row;
            let row = handler.grid.alt.row_mut(row_idx);
            if prev_col < row.len() {
                let base_col = if row[prev_col].ch == WIDE_CONT && prev_col > 0 {
                    prev_col - 1
                } else {
                    prev_col
                };
                let (should_join, should_widen) = can_join_prev_cell(
                    &row[base_col],
                    &handler.grid.extra_table,
                    c,
                    is_ext,
                    grapheme_cluster,
                );
                if !should_join {
                    return false;
                }
                let was_narrow = base_col == prev_col;
                let base_ch = row[base_col].ch;
                let cell = &mut row[base_col];
                let extra = Cell::extra_mut(&mut handler.grid.extra_table, cell);
                let idx = extra.suffix_len as usize;
                if idx < MAX_CELL_SUFFIX {
                    extra.suffix[idx] = c;
                    extra.suffix_len = idx as u8 + 1;
                    handler.grid.extra_dirty = true;
                }
                // VS15 (U+FE0E) requests narrow text presentation for wide
                // emoji bases.
                let narrows_base = grapheme_cluster
                    && c == '\u{FE0E}'
                    && scrollback::vs15_narrows(base_ch)
                    && !was_narrow;
                if narrows_base {
                    row[base_col + 1] = Cell::BLANK;
                    handler.grid.alt.state.cursor_col = base_col + 1;
                    handler.grid.alt.state.pending_wrap = false;
                    handler.grid.cursor.col = base_col + 1;
                    handler.grid.cursor.pending_wrap = false;
                    return true;
                }
                // VS16 (U+FE0F), spacing marks, ZWJ, or RI/skin-tone joins promote
                // a narrow base to 2-cell presentation: insert WIDE_CONT and
                // advance the cursor.
                if should_widen && was_narrow && base_col + 1 < cols {
                    let base_cell = row[base_col];
                    row[base_col + 1] = Cell {
                        ch: WIDE_CONT,
                        ..base_cell
                    };
                    if base_col + 2 < cols && row[base_col + 2].ch == WIDE_CONT {
                        row[base_col + 2] = Cell::BLANK;
                    }
                    handler.grid.alt.state.cursor_col = base_col + 2;
                    if handler.grid.alt.state.cursor_col >= cols {
                        if handler.grid.alt.state.auto_wrap {
                            handler.grid.alt.state.pending_wrap = true;
                        } else {
                            handler.grid.alt.state.cursor_col = cols.saturating_sub(1);
                        }
                    }
                    handler.grid.cursor.col = handler.grid.alt.state.cursor_col;
                    handler.grid.cursor.pending_wrap = handler.grid.alt.state.pending_wrap;
                }
                return true;
            }
        } else {
            let cols = handler.grid.cols();
            let row_idx = handler.grid.cursor.row;
            let state = &handler.grid.state;
            let extra_table = &mut handler.grid.extra_table;
            let mut widened_base: Option<usize> = None;
            let mut narrowed_base: Option<usize> = None;
            let mut attached = false;
            let mut mutated_extra = false;
            state.with_row_mut_cached(row_idx, prev_col.saturating_sub(1), cols, |row| {
                if prev_col < row.len() {
                    let base_col = if row[prev_col].ch == WIDE_CONT && prev_col > 0 {
                        prev_col - 1
                    } else {
                        prev_col
                    };
                    let (should_join, should_widen) = can_join_prev_cell(
                        &row[base_col],
                        extra_table,
                        c,
                        is_ext,
                        grapheme_cluster,
                    );
                    if !should_join {
                        return;
                    }
                    let was_narrow = base_col == prev_col;
                    let base_ch = row[base_col].ch;
                    let cell = &mut row[base_col];
                    let extra = Cell::extra_mut(extra_table, cell);
                    let idx = extra.suffix_len as usize;
                    if idx < MAX_CELL_SUFFIX {
                        extra.suffix[idx] = c;
                        extra.suffix_len = idx as u8 + 1;
                        mutated_extra = true;
                    }
                    if grapheme_cluster
                        && c == '\u{FE0E}'
                        && scrollback::vs15_narrows(base_ch)
                        && !was_narrow
                        && base_col + 1 < cols
                    {
                        row[base_col + 1] = Cell::BLANK;
                        narrowed_base = Some(base_col);
                    } else if should_widen && was_narrow && base_col + 1 < cols {
                        let base_cell = row[base_col];
                        row[base_col + 1] = Cell {
                            ch: WIDE_CONT,
                            ..base_cell
                        };
                        if base_col + 2 < cols && row[base_col + 2].ch == WIDE_CONT {
                            row[base_col + 2] = Cell::BLANK;
                        }
                        widened_base = Some(base_col);
                    }
                    attached = true;
                }
            });
            if mutated_extra {
                handler.grid.extra_dirty = true;
            }
            if let Some(base_col) = narrowed_base {
                handler.grid.cursor.col = base_col + 1;
                handler.grid.cursor.pending_wrap = false;
            } else if let Some(base_col) = widened_base {
                handler.grid.cursor.col = base_col + 2;
                if handler.grid.cursor.col >= cols {
                    if handler.grid.auto_wrap {
                        handler.grid.cursor.pending_wrap = true;
                    } else {
                        handler.grid.cursor.col = cols.saturating_sub(1);
                    }
                }
            }
            if attached {
                return true;
            }
        }
    }
    if is_ext {
        !scrollback::is_skin_tone(c)
            && !(grapheme_cluster && (scrollback::is_spacing_mark(c) || scrollback::is_virama(c)))
    } else {
        false
    }
}

fn translate_char(handler: &mut TermHandler, c: char) -> char {
    if (c as u32) <= 0x7f {
        let byte = c as u8;
        let translated = handler.charset.translate(byte);
        handler.charset.single_shift = None;
        translated
    } else {
        c
    }
}

pub fn dispatch_print(handler: &mut TermHandler, c: char) {
    handler.last_char = c;
    if matches!(c as u32, 0x80..=0x9f) || c == '\u{200B}' || c == '\u{FEFF}' {
        return;
    }
    if attach_extender(handler, c) {
        return;
    }
    let translated = translate_char(handler, c);
    let w = scrollback::char_col_width(translated);
    let ul = handler.sgr.underline_color;
    let hyperlink_id = handler.hyperlink.current_id;
    handler.grid.place_cell(
        Cell {
            ch: translated,
            fg: handler.sgr.fg,
            bg: handler.sgr.bg,
            flags: handler.sgr.flags,
            extra_index: 0,
        },
        w,
        ul,
        hyperlink_id,
    );
}

pub fn dispatch_print_bulk(handler: &mut TermHandler, s: &str) {
    let fg = handler.sgr.fg;
    let bg = handler.sgr.bg;
    let flags = handler.sgr.flags;
    let ul = handler.sgr.underline_color;
    let hyperlink_id = handler.hyperlink.current_id;

    // Fast path: bulk-write UTF-8 runs directly into row slices (both main and
    // alt screens) when simple conditions hold.
    let insert_mode = if handler.grid.is_alt {
        handler.grid.alt.state.insert_mode
    } else {
        handler.grid.insert_mode
    };
    if !insert_mode
        && ul == 0
        && hyperlink_id == 0
        && handler.charset.single_shift.is_none()
        && matches!(handler.charset.current_gl(), crate::term::Charset::Ascii)
    {
        let mut rest = s;
        while !rest.is_empty() {
            let consumed = handler.grid.write_str_fast(rest, fg, bg, flags);
            if consumed > 0 {
                if let Some(last) = rest[..consumed].chars().next_back() {
                    handler.last_char = last;
                }
                rest = &rest[consumed..];
                if rest.is_empty() {
                    return;
                }
            }
            // Handle the single zero-width / combining char that paused the fast path.
            let mut chars = rest.chars();
            let Some(c) = chars.next() else {
                break;
            };
            rest = chars.as_str();
            handler.last_char = c;
            if matches!(c as u32, 0x80..=0x9f) || c == '\u{200B}' || c == '\u{FEFF}' {
                continue;
            }
            if attach_extender(handler, c) {
                continue;
            }
            let w = scrollback::char_col_width(c);
            handler.grid.place_cell(
                Cell {
                    ch: c,
                    fg,
                    bg,
                    flags,
                    extra_index: 0,
                },
                w,
                0,
                0,
            );
        }
        return;
    }

    for c in s.chars() {
        handler.last_char = c;
        if matches!(c as u32, 0x80..=0x9f) || c == '\u{200B}' || c == '\u{FEFF}' {
            continue;
        }
        if attach_extender(handler, c) {
            continue;
        }
        let translated = translate_char(handler, c);
        if (translated as u32) <= 0x7f {
            handler
                .grid
                .write_ascii(translated, fg, bg, flags, ul, hyperlink_id);
        } else {
            let w = scrollback::char_col_width(translated);
            handler.grid.place_cell(
                Cell {
                    ch: translated,
                    fg,
                    bg,
                    flags,
                    extra_index: 0,
                },
                w,
                ul,
                hyperlink_id,
            );
        }
    }
}

pub fn dispatch_print_ascii_bulk(handler: &mut TermHandler, bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    let fg = handler.sgr.fg;
    let bg = handler.sgr.bg;
    let flags = handler.sgr.flags;
    let ul = handler.sgr.underline_color;
    let hyperlink_id = handler.hyperlink.current_id;

    let mut slice = bytes;
    if handler.charset.single_shift.is_some() {
        let first_charset = handler.charset.current_gl();
        handler.charset.single_shift = None;
        let ch = first_charset.translate(slice[0]);
        handler.last_char = ch;
        handler
            .grid
            .write_ascii(ch, fg, bg, flags, ul, hyperlink_id);
        slice = &slice[1..];
    }

    let charset = handler.charset.current_gl();
    let insert_mode = if handler.grid.is_alt {
        handler.grid.alt.state.insert_mode
    } else {
        handler.grid.insert_mode
    };
    if !slice.is_empty()
        && matches!(charset, crate::term::Charset::Ascii)
        && !insert_mode
        && ul == 0
        && hyperlink_id == 0
    {
        handler.last_char = *slice.last().unwrap() as char;
        handler.grid.write_ascii_slice(slice, fg, bg, flags);
        return;
    }

    for &b in slice {
        let ch = charset.translate(b);
        handler.last_char = ch;
        handler
            .grid
            .write_ascii(ch, fg, bg, flags, ul, hyperlink_id);
    }
}

pub fn dispatch_execute(handler: &mut TermHandler, byte: u8) {
    match byte {
        0x05 => handler.queue_response_always(b"navix\r"),
        0x07 => {
            handler.output.bell_pending = true;
        },
        0x08 => {
            handler.grid.clear_pending_wrap();
            handler.grid.backspace();
        },
        0x09 => {
            handler.grid.clear_pending_wrap();
            handler.grid.tab_next();
        },
        0x0a..=0x0c => {
            handler.grid.clear_pending_wrap();
            handler.grid.newline();
            if handler.modes & MODE_NEWLINE != 0 {
                handler.grid.carriage_return();
            }
        },
        0x0d => {
            handler.grid.clear_pending_wrap();
            handler.grid.carriage_return();
        },
        0x0e => handler.charset.shift_out(),
        0x0f => handler.charset.shift_in(),
        // C1 controls
        0x84 => {
            handler.grid.clear_pending_wrap();
            handler.grid.newline(); // IND
        },
        0x85 => {
            // NEL
            handler.grid.clear_pending_wrap();
            handler.grid.newline();
            handler.grid.carriage_return();
        },
        0x88 => handler.grid.tab_set(), // HTS
        0x8d => {
            handler.grid.clear_pending_wrap();
            crate::term::vte::esc::reverse_index(handler); // RI
        },
        0x8e => handler
            .charset
            .single_shift(crate::term::charset::GlMap::G2), // SS2
        0x8f => handler
            .charset
            .single_shift(crate::term::charset::GlMap::G3), // SS3
        _ => {},
    }
}
