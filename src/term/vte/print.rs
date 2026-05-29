use crate::term::vte::handler::TermHandler;
use crate::term::cell::{Cell, char_col_width};

pub fn dispatch_print(h: &mut TermHandler, c: char) {
    h.last_char = c;
    if c == '\u{200B}' || c == '\u{FEFF}' {
        return;
    }
    if c == '\u{200C}' || c == '\u{200D}' {
        if h.grid.cursor_col > 0 {
            let prev_col = h.grid.cursor_col - 1;
            let row = if h.grid.is_alt {
                h.grid.alt.row_mut(h.grid.cursor_row)
            } else {
                unsafe { h.grid.scrollback.row_raw_mut(h.grid.cursor_row) }
            };
            if prev_col < row.len() {
                row[prev_col].suffix = c;
            }
        }
        return;
    }
    h.charset.single_shift = None;
    let w = char_col_width(c);
    h.grid.place_cell(
        Cell {
            ch: c,
            fg: h.sgr.fg,
            bg: h.sgr.bg,
            flags: h.sgr.flags,
            suffix: '\0',
            underline_color: h.sgr.underline_color,
        },
        w,
    );
}

pub fn dispatch_print_bulk(h: &mut TermHandler, s: &str) {
    for c in s.chars() {
        h.last_char = c;
        if c == '\u{200B}' || c == '\u{FEFF}' {
            continue;
        }
        if c == '\u{200C}' || c == '\u{200D}' {
            if h.grid.cursor_col > 0 {
                let prev_col = h.grid.cursor_col - 1;
                let row = if h.grid.is_alt {
                    h.grid.alt.row_mut(h.grid.cursor_row)
                } else {
                    unsafe { h.grid.scrollback.row_raw_mut(h.grid.cursor_row) }
                };
                if prev_col < row.len() {
                    row[prev_col].suffix = c;
                }
            }
            continue;
        }
        if (c as u32) <= 0x7F {
            h.grid
                .write_ascii(c, h.sgr.fg, h.sgr.bg, h.sgr.flags, h.sgr.underline_color);
        } else {
            let w = char_col_width(c);
            h.grid.place_cell(
                Cell {
                    ch: c,
                    fg: h.sgr.fg,
                    bg: h.sgr.bg,
                    flags: h.sgr.flags,
                    suffix: '\0',
                    underline_color: h.sgr.underline_color,
                },
                w,
            );
        }
    }
}

pub fn dispatch_execute(h: &mut TermHandler, byte: u8) {
    match byte {
        0x05 => h.queue_response_always(b"navix\r"),
        0x07 => {}
        0x08 => h.grid.backspace(),
        0x09 => h.grid.tab_next(),
        0x0A..=0x0C => {
            h.grid.newline();
            if h.newline_mode {
                h.grid.carriage_return();
            }
        }
        0x0D => h.grid.carriage_return(),
        0x0E => h.charset.shift_out(),
        0x0F => h.charset.shift_in(),
        _ => {}
    }
}
