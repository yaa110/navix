use std::fmt::Write;

use crate::term::{
    scrollback,
    vte::{
        handler::TermHandler,
        mode,
        types::{ColorEntry, PendingResponse},
    },
};

const RESPONSE_QUEUE_CAP: usize = 48;

pub fn queue(handler: &mut TermHandler, data: &[u8]) {
    if handler.output.pending_responses.len() >= RESPONSE_QUEUE_CAP {
        return;
    }
    handler.output.pending_responses.push(PendingResponse {
        data: data.to_vec(),
    });
}

pub fn queue_always(handler: &mut TermHandler, data: &[u8]) {
    if handler.output.pending_responses.len() >= RESPONSE_QUEUE_CAP {
        return;
    }
    handler.output.pending_responses.push(PendingResponse {
        data: data.to_vec(),
    });
}

pub fn flush(handler: &mut TermHandler) -> Vec<Vec<u8>> {
    std::mem::take(&mut handler.output.pending_responses)
        .into_iter()
        .map(|r| r.data)
        .collect()
}

pub fn respond_da(handler: &mut TermHandler, full: bool) {
    if full {
        queue(handler, b"\x1b[?62;22;4c");
    } else {
        queue(handler, b"\x1b[?1;0c");
    }
}

pub fn respond_da2(handler: &mut TermHandler) {
    queue(handler, b"\x1b[>65;1;0c");
}

pub fn respond_da3(handler: &mut TermHandler) {
    queue_always(handler, b"\x1bP!|00000000\x1b\\");
}

pub fn respond_xtversion(handler: &mut TermHandler) {
    queue(handler, b"\x1bP>|zepix\x1b\\");
}

pub fn respond_dsr(handler: &mut TermHandler, mode: u16) {
    match mode {
        5 => queue(handler, b"\x1b[0n"),
        6 => {
            use crate::term::vte::types::MODE_ORIGIN;
            let screen_row = if handler.grid.is_alt {
                handler.grid.cursor.row
            } else {
                let sb_len = handler
                    .grid
                    .state
                    .scrollback
                    .len()
                    .max(handler.grid.cursor.row + 1);
                let viewport_top = sb_len.saturating_sub(handler.grid.rows());
                handler.grid.cursor.row.saturating_sub(viewport_top)
            };
            let row = if handler.modes & MODE_ORIGIN != 0 {
                screen_row.saturating_sub(handler.grid.scroll_region_top) + 1
            } else {
                screen_row + 1
            };
            let col = handler
                .grid
                .cursor
                .col
                .min(handler.grid.cols().saturating_sub(1))
                + 1;
            let mut response = String::new();
            let _ = write!(&mut response, "\x1b[{};{}R", row, col);
            queue(handler, response.as_bytes());
        },
        _ => {},
    }
}

fn scale16(c: u8) -> u16 {
    (c as u16) * 0x0101
}

pub fn respond_color(handler: &mut TermHandler, bg: bool) {
    let color = if bg { handler.sgr.bg } else { handler.sgr.fg };
    let kind = if bg { 11 } else { 10 };
    let decoded = if color == 0 {
        if bg {
            if handler.color.is_dark_scheme {
                format!("rgb:{:04x}/{:04x}/{:04x}", 0u16, 0u16, 0u16)
            } else {
                format!("rgb:{:04x}/{:04x}/{:04x}", 0xffffu16, 0xffffu16, 0xffffu16)
            }
        } else if handler.color.is_dark_scheme {
            format!("rgb:{:04x}/{:04x}/{:04x}", 0xffffu16, 0xffffu16, 0xffffu16)
        } else {
            format!("rgb:{:04x}/{:04x}/{:04x}", 0u16, 0u16, 0u16)
        }
    } else {
        decode_color(handler, color)
    };
    let response = format!("\x1b]{};{}\x07", kind, decoded);
    queue_always(handler, response.as_bytes());
}

pub fn respond_cursor_color(handler: &mut TermHandler) {
    if let Some((r, g, b)) = handler.cursor.color {
        let response = format!(
            "\x1b]12;rgb:{:04x}/{:04x}/{:04x}\x07",
            scale16(r),
            scale16(g),
            scale16(b)
        );
        queue_always(handler, response.as_bytes());
    }
}

pub fn respond_highlight_bg(handler: &mut TermHandler) {
    if let Some((r, g, b)) = handler.color.highlight_bg {
        let response = format!(
            "\x1b]17;rgb:{:04x}/{:04x}/{:04x}\x07",
            scale16(r),
            scale16(g),
            scale16(b)
        );
        queue_always(handler, response.as_bytes());
    }
}

pub fn respond_highlight_fg(handler: &mut TermHandler) {
    if let Some((r, g, b)) = handler.color.highlight_fg {
        let response = format!(
            "\x1b]19;rgb:{:04x}/{:04x}/{:04x}\x07",
            scale16(r),
            scale16(g),
            scale16(b)
        );
        queue_always(handler, response.as_bytes());
    }
}

pub fn respond_decrqm(handler: &mut TermHandler, mode: u16, is_private: bool) {
    let val = if is_private {
        let recognized = matches!(
            mode,
            1 | 5
                | 6
                | 7
                | 8
                | 9
                | 12
                | 25
                | 45
                | 47
                | 66
                | 67
                | 69
                | 1000
                | 1002
                | 1003
                | 1004
                | 1005
                | 1006
                | 1015
                | 1016
                | 1036
                | 1039
                | 1045
                | 1047
                | 1048
                | 1049
                | 2004
                | 2026
                | 2027
                | 2031
                | 2048
        );
        if !recognized {
            0
        } else if mode::get_state(handler, mode) {
            1
        } else {
            2
        }
    } else {
        match mode {
            4 => {
                if handler.grid.insert_mode {
                    1
                } else {
                    2
                }
            },
            20 => {
                if handler.modes & crate::term::vte::types::MODE_NEWLINE != 0 {
                    1
                } else {
                    2
                }
            },
            _ => 0,
        }
    };
    let response = if is_private {
        format!("\x1b[?{};{}$y", mode, val)
    } else {
        format!("\x1b[{};{}$y", mode, val)
    };
    queue(handler, response.as_bytes());
}

pub fn respond_color_scheme(handler: &mut TermHandler) {
    let v = if handler.color.is_dark_scheme { 1 } else { 2 };
    let response = format!("\x1b[?997;{}n", v);
    queue(handler, response.as_bytes());
}

pub fn respond_xtgettcap(handler: &mut TermHandler, _params: &[u16]) {
    let response = "\x1bP+rTN;RGBC;AX;XT\x1b\\";
    queue_always(handler, response.as_bytes());
}

pub fn respond_decrqss(handler: &mut TermHandler, kind: u16) {
    match kind {
        0 => {
            let sgr = &handler.sgr;
            let response = format!(
                "\x1bP1$r{};{};{};{};{};{};{};{};{};{};{};{}m\x1b\\",
                sgr_flag(sgr.flags, scrollback::FLAG_BOLD),
                sgr_flag(sgr.flags, scrollback::FLAG_DIM),
                sgr_flag(sgr.flags, scrollback::FLAG_ITALIC),
                sgr_flag_or(
                    sgr.flags,
                    scrollback::FLAG_UNDERLINE
                        | scrollback::FLAG_DOUBLE_UNDERLINE
                        | scrollback::FLAG_CURLY_UNDERLINE
                        | scrollback::FLAG_DOTTED_UNDERLINE
                        | scrollback::FLAG_DASHED_UNDERLINE
                ),
                sgr_flag(sgr.flags, scrollback::FLAG_BLINK),
                sgr_flag(sgr.flags, scrollback::FLAG_INVERSE),
                sgr_flag(sgr.flags, scrollback::FLAG_HIDDEN),
                sgr_flag(sgr.flags, scrollback::FLAG_STRIKETHROUGH),
                decode_color(handler, sgr.fg),
                decode_color(handler, sgr.bg),
                if sgr.underline_color != 0 {
                    decode_color(handler, sgr.underline_color)
                } else {
                    String::new()
                },
                sgr_flag(sgr.flags, scrollback::FLAG_OVERLINED),
            );
            queue_always(handler, response.as_bytes());
        },
        1 => {
            let style = match handler.cursor.shape {
                zepix_vte::CursorShape::BlinkingBlock => 1,
                zepix_vte::CursorShape::SteadyBlock => 2,
                zepix_vte::CursorShape::BlinkingUnderline => 3,
                zepix_vte::CursorShape::SteadyUnderline => 4,
                zepix_vte::CursorShape::BlinkingBar => 5,
                zepix_vte::CursorShape::SteadyBar => 6,
                _ => 0,
            };
            let response = format!("\x1bP1$r{} q\x1b\\", style);
            queue_always(handler, response.as_bytes());
        },
        2 => {
            let top = handler.grid.scroll_region_top + 1;
            let bottom = (handler.grid.scroll_region_bottom + 1).min(handler.grid.rows());
            let response = format!("\x1bP1$r{};{}r\x1b\\", top, bottom);
            queue_always(handler, response.as_bytes());
        },
        3 => {
            let left = handler.grid.margin_left + 1;
            let right = handler.grid.margin_right + 1;
            let response = format!("\x1bP1$r{};{}s\x1b\\", left, right);
            queue_always(handler, response.as_bytes());
        },
        _ => {},
    }
}

fn sgr_flag(flags: u16, mask: u16) -> u16 {
    if flags & mask != 0 { 1 } else { 0 }
}

fn sgr_flag_or(flags: u16, mask: u16) -> &'static str {
    if flags & mask != 0 { "1" } else { "0" }
}

pub fn decode_color(handler: &TermHandler, color: u32) -> String {
    if color == 0 {
        return String::new();
    }
    if color <= 256 {
        let index = (color - 1) as u8;
        let entry = &handler.color.palette[index as usize];
        return format!(
            "rgb:{:04x}/{:04x}/{:04x}",
            scale16(entry.r),
            scale16(entry.g),
            scale16(entry.b)
        );
    }
    let r = ((color >> 24) & 0xff) as u8;
    let g = ((color >> 16) & 0xff) as u8;
    let b = ((color >> 8) & 0xff) as u8;
    format!(
        "rgb:{:04x}/{:04x}/{:04x}",
        scale16(r),
        scale16(g),
        scale16(b)
    )
}

pub fn parse_rgb(payload: &str) -> Option<(u8, u8, u8)> {
    if let Some(hex) = payload.strip_prefix('#') {
        if hex.is_ascii() && hex.len() >= 6 {
            return Some((
                u8::from_str_radix(&hex[0..2], 16).ok()?,
                u8::from_str_radix(&hex[2..4], 16).ok()?,
                u8::from_str_radix(&hex[4..6], 16).ok()?,
            ));
        }
        return None;
    }
    let parts: Vec<&str> = payload.split('/').collect();
    if parts.len() == 3 {
        let r = parse_color_component(parts.first()?);
        let g = parse_color_component(parts.get(1)?);
        let b = parse_color_component(parts.get(2)?);
        return Some((r, g, b));
    }
    let parts: Vec<&str> = payload.split(';').collect();
    if parts.len() == 3 {
        return Some((
            parts.first()?.parse().ok()?,
            parts.get(1)?.parse().ok()?,
            parts.get(2)?.parse().ok()?,
        ));
    }
    None
}

fn parse_color_component(s: &str) -> u8 {
    let stripped = s.trim_start_matches("rgb:").trim_start_matches("rgbi:");
    let value = u16::from_str_radix(stripped, 16).unwrap_or(0);
    if value > 255 {
        (value >> 8) as u8
    } else {
        value as u8
    }
}

pub fn apply_palette_color(handler: &mut TermHandler, index: usize, r: u8, g: u8, b: u8) {
    if index < 256 {
        handler.color.palette[index] = ColorEntry { r, g, b };
    }
}

pub fn reset_palette_color(handler: &mut TermHandler, index: usize) {
    if index < 256 {
        let defaults = crate::term::vte::state::ColorState::xterm_palette();
        handler.color.palette[index] = defaults[index];
    }
}
