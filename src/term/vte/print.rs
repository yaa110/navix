use crate::term::{
    cell::{Cell, char_col_width},
    vte::{handler::TermHandler, types::MODE_NEWLINE},
};

fn is_grapheme_extender(c: char) -> bool {
    matches!(
        c,
        '\u{200C}'
            | '\u{200D}'
            | '\u{0300}'..='\u{036F}'
            | '\u{1F3FB}'..='\u{1F3FF}'
            | '\u{E0020}'..='\u{E007F}'
    )
}

fn attach_extender(handler: &mut TermHandler, c: char) -> bool {
    if !is_grapheme_extender(c) {
        return false;
    }
    if handler.grid.cursor_col > 0 && handler.grid.scrollback.len() > 0 {
        let prev_col = handler.grid.cursor_col - 1;
        let row = if handler.grid.is_alt {
            handler.grid.alt.row_mut(handler.grid.cursor_row)
        } else {
            unsafe { handler.grid.scrollback.row_raw_mut(handler.grid.cursor_row) }
        };
        if prev_col < row.len() {
            let cell = &mut row[prev_col];
            let idx = cell.suffix_len as usize;
            if idx < 3 {
                cell.suffix[idx] = c;
                cell.suffix_len = idx as u8 + 1;
                return true;
            }
        }
    }
    true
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
    let w = char_col_width(translated);
    let hyperlink_id = handler.current_hyperlink_id;
    handler.grid.place_cell(
        Cell {
            ch: translated,
            fg: handler.sgr.fg,
            bg: handler.sgr.bg,
            flags: handler.sgr.flags,
            suffix: ['\0'; 3],
            suffix_len: 0,
            underline_color: handler.sgr.underline_color,
            hyperlink_id,
        },
        w,
    );
}

pub fn dispatch_print_bulk(handler: &mut TermHandler, s: &str) {
    let fg = handler.sgr.fg;
    let bg = handler.sgr.bg;
    let flags = handler.sgr.flags;
    let ul = handler.sgr.underline_color;
    let hyperlink_id = handler.current_hyperlink_id;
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
            let w = char_col_width(translated);
            handler.grid.place_cell(
                Cell {
                    ch: translated,
                    fg,
                    bg,
                    flags,
                    suffix: ['\0'; 3],
                    suffix_len: 0,
                    underline_color: ul,
                    hyperlink_id,
                },
                w,
            );
        }
    }
}

pub fn dispatch_print_ascii_bulk(handler: &mut TermHandler, bytes: &[u8]) {
    let fg = handler.sgr.fg;
    let bg = handler.sgr.bg;
    let flags = handler.sgr.flags;
    let ul = handler.sgr.underline_color;
    let hyperlink_id = handler.current_hyperlink_id;
    let charset = handler.charset.current_gl();
    handler.charset.single_shift = None;

    for &b in bytes {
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
        0x05 => handler.queue_response_always(b"navix\r"),
        0x07 => {
            handler.bell_pending = true;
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
        _ => {},
    }
}
