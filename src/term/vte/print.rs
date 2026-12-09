use unicode_width::UnicodeWidthChar;

use crate::term::{
    scrollback::{self, Cell, MAX_CELL_SUFFIX, WIDE_CONT},
    vte::{
        handler::TermHandler,
        types::{MODE_GRAPHEME_CLUSTER, MODE_NEWLINE},
    },
};

#[inline]
fn is_regional_indicator(c: char) -> bool {
    matches!(c as u32, 0x1f1e6..=0x1f1ff)
}

#[inline]
fn can_join_prev_cell(
    base_cell: &Cell,
    extra_table: &[scrollback::CellExtra],
    c: char,
    is_ext: bool,
    grapheme_cluster: bool,
) -> (bool, bool) {
    if is_ext {
        // Under Mode 2027 (grapheme clustering), VS16 (U+FE0F), Fitzpatrick
        // skin tone modifiers (U+1F3FB..=U+1F3FF), and Combining Enclosing
        // Keycap (U+20E3) promote a narrow emoji base to 2-cell presentation.
        let widens = grapheme_cluster
            && (c == '\u{FE0F}' || c == '\u{20E3}' || matches!(c as u32, 0x1f3fb..=0x1f3ff));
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
    // Regional Indicator pair (flag emojis like 🇺🇸): join second RI onto first.
    if is_regional_indicator(c)
        && is_regional_indicator(base_cell.ch)
        && extra.is_none_or(|ex| ex.suffix_len == 0)
    {
        return (true, true);
    }
    (false, false)
}

fn attach_extender(handler: &mut TermHandler, c: char) -> bool {
    let is_ext = matches!(c as u32,
        0x200c
        | 0x200d
        | 0x0300..=0x036f
        | 0x1ab0..=0x1aff
        | 0x1dc0..=0x1dff
        | 0x20d0..=0x20ff
        | 0x0483..=0x0489
        | 0x0610..=0x061a
        | 0x064b..=0x065f
        | 0x0670
        | 0x06d6..=0x06dc
        | 0x06df..=0x06e8
        | 0x06ea..=0x06ed
        | 0x0711
        | 0x0730..=0x074a
        | 0x07a6..=0x07b0
        | 0x0901..=0x0903
        | 0x093a..=0x094d
        | 0x0951..=0x0957
        | 0x0962..=0x0963
        | 0x0981..=0x0983
        | 0x09bc
        | 0x09be..=0x09c4
        | 0x09c7..=0x09c8
        | 0x09cb..=0x09cd
        | 0x09d7
        | 0x09e2..=0x09e3
        | 0x0a01..=0x0a03
        | 0x0a3c
        | 0x0a3e..=0x0a42
        | 0x0a47..=0x0a48
        | 0x0a4b..=0x0a4d
        | 0x0a70..=0x0a71
        | 0x0a81..=0x0a83
        | 0x0abc
        | 0x0abe..=0x0ac5
        | 0x0ac7..=0x0ac9
        | 0x0acb..=0x0acd
        | 0x0ae2..=0x0ae3
        | 0x0b01..=0x0b03
        | 0x0b3c
        | 0x0b3e..=0x0b43
        | 0x0b47..=0x0b48
        | 0x0b4b..=0x0b4d
        | 0x0b56..=0x0b57
        | 0x0b62..=0x0b63
        | 0x0b82
        | 0x0bbe..=0x0bc2
        | 0x0bc6..=0x0bc8
        | 0x0bca..=0x0bcd
        | 0x0bd7
        | 0x0c00..=0x0c03
        | 0x0c3e..=0x0c44
        | 0x0c46..=0x0c48
        | 0x0c4a..=0x0c4d
        | 0x0c55..=0x0c56
        | 0x0c62..=0x0c63
        | 0x0c81..=0x0c83
        | 0x0cbc
        | 0x0cbe..=0x0cc4
        | 0x0cc6..=0x0cc8
        | 0x0cca..=0x0ccd
        | 0x0cd5..=0x0cd6
        | 0x0ce2..=0x0ce3
        | 0x0d00..=0x0d03
        | 0x0d3b..=0x0d3c
        | 0x0d3e..=0x0d44
        | 0x0d46..=0x0d48
        | 0x0d4a..=0x0d4d
        | 0x0d57
        | 0x0d62..=0x0d63
        | 0x0d82..=0x0d83
        | 0x0dca
        | 0x0dcf..=0x0dd4
        | 0x0dd6
        | 0x0dd8..=0x0ddf
        | 0x0df2..=0x0df3
        | 0x0e31
        | 0x0e33..=0x0e3a
        | 0x0e47..=0x0e4e
        | 0x0eb1
        | 0x0eb3..=0x0eb9
        | 0x0ebb..=0x0ebc
        | 0x0ec8..=0x0ecd
        | 0x0f18..=0x0f19
        | 0x0f35
        | 0x0f37
        | 0x0f39
        | 0x0f3e..=0x0f3f
        | 0x0f71..=0x0f84
        | 0x0f86..=0x0f87
        | 0x0f8d..=0x0fbc
        | 0x0fc6
        | 0x102b..=0x103e
        | 0x1056..=0x1059
        | 0x105e..=0x1060
        | 0x1062..=0x1064
        | 0x1067..=0x106d
        | 0x1071..=0x1074
        | 0x1082..=0x108d
        | 0x108f
        | 0x109a..=0x109d
        | 0x302a..=0x302f
        | 0x3099..=0x309c
        | 0x1f3fb..=0x1f3ff
        | 0xe0020..=0xe007f
        | 0xfe00..=0xfe0f
        | 0xfe20..=0xfe2f
    ) || ((c as u32) >= 0x80 && c.width() == Some(0));
    let grapheme_cluster = handler.modes & MODE_GRAPHEME_CLUSTER != 0;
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
                let cell = &mut row[base_col];
                let extra = Cell::extra_mut(&mut handler.grid.extra_table, cell);
                let idx = extra.suffix_len as usize;
                if idx < MAX_CELL_SUFFIX {
                    extra.suffix[idx] = c;
                    extra.suffix_len = idx as u8 + 1;
                    handler.grid.extra_dirty = true;
                }
                // VS16 (U+FE0F), ZWJ, or RI flag pairs promote a narrow base to
                // 2-cell emoji presentation: insert WIDE_CONT and advance cursor.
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
            let scrollback = handler.grid.scrollback();
            let row_idx = handler.grid.cursor.row;
            let extra_table = &mut handler.grid.extra_table;
            let mut widened_base: Option<usize> = None;
            let mut attached = false;
            let mut mutated_extra = false;
            scrollback.with_row_mut(row_idx, |row| {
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
                    let cell = &mut row[base_col];
                    let extra = Cell::extra_mut(extra_table, cell);
                    let idx = extra.suffix_len as usize;
                    if idx < MAX_CELL_SUFFIX {
                        extra.suffix[idx] = c;
                        extra.suffix_len = idx as u8 + 1;
                        mutated_extra = true;
                    }
                    if should_widen && was_narrow && base_col + 1 < cols {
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
            if let Some(base_col) = widened_base {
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
    is_ext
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
    if c == '\u{200B}' || c == '\u{FEFF}' {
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
    for c in s.chars() {
        handler.last_char = c;
        if c == '\u{200B}' || c == '\u{FEFF}' {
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
    if !slice.is_empty()
        && matches!(charset, crate::term::Charset::Ascii)
        && !handler.grid.is_alt
        && !handler.grid.insert_mode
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
    handler.grid.clear_pending_wrap();
    match byte {
        0x05 => handler.queue_response_always(b"zepix\r"),
        0x07 => {
            handler.output.bell_pending = true;
        },
        0x08 => handler.grid.backspace(),
        0x09 => handler.grid.tab_next(),
        0x0a..=0x0c => {
            handler.grid.newline();
            if handler.modes & MODE_NEWLINE != 0 {
                handler.grid.carriage_return();
            }
        },
        0x0d => handler.grid.carriage_return(),
        0x0e => handler.charset.shift_out(),
        0x0f => handler.charset.shift_in(),
        // C1 controls
        0x84 => handler.grid.newline(), // IND
        0x85 => {
            // NEL
            handler.grid.newline();
            handler.grid.carriage_return();
        },
        0x88 => handler.grid.tab_set(),                        // HTS
        0x8d => crate::term::vte::esc::reverse_index(handler), // RI
        0x8e => handler
            .charset
            .single_shift(crate::term::charset::GlMap::G2), // SS2
        0x8f => handler
            .charset
            .single_shift(crate::term::charset::GlMap::G3), // SS3
        _ => {},
    }
}
