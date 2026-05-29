use std::fmt::Write;

use crate::term::{
    cell::{FLAG_BLINK, FLAG_BOLD, FLAG_INVERSE, FLAG_ITALIC, FLAG_UNDERLINE},
    vte::{
        handler::TermHandler,
        mode,
        types::{ColorEntry, PendingResponse},
    },
};

pub fn queue(h: &mut TermHandler, data: &[u8]) {
    if h.send_receive_mode {
        h.pending_responses.push(PendingResponse {
            data: data.to_vec(),
        });
    }
}

pub fn queue_always(h: &mut TermHandler, data: &[u8]) {
    h.pending_responses.push(PendingResponse {
        data: data.to_vec(),
    });
}

pub fn flush(h: &mut TermHandler) -> Vec<Vec<u8>> {
    std::mem::take(&mut h.pending_responses)
        .into_iter()
        .map(|r| r.data)
        .collect()
}

pub fn respond_da(h: &mut TermHandler, full: bool) {
    if full {
        queue(h, b"\x1b[?62;22;4c");
    } else {
        queue(h, b"\x1b[?1;0c");
    }
}

pub fn respond_da2(h: &mut TermHandler) {
    queue(h, b"\x1b[>65;1;0c");
}

pub fn respond_da3(h: &mut TermHandler) {
    queue_always(h, b"\x1bP!|00000000\x1b\\");
}

pub fn respond_xtversion(h: &mut TermHandler) {
    queue(h, b"\x1bP>|navix\x1b\\");
}

pub fn respond_dsr(h: &mut TermHandler, mode: u16) {
    match mode {
        5 => queue(h, b"\x1b[0n"),
        6 => {
            let row = h.grid.cursor_row + 1;
            let col = h.grid.cursor_col + 1;
            let mut response = String::new();
            let _ = write!(&mut response, "\x1b[{};{}R", row, col);
            queue(h, response.as_bytes());
        },
        _ => {},
    }
}

pub fn respond_color(h: &mut TermHandler, bg: bool) {
    let color = if bg { h.sgr.bg } else { h.sgr.fg };
    let kind = if bg { 11 } else { 10 };
    let decoded = decode_color(h, color);
    let response = format!("\x1b]{};{}\x07", kind, decoded);
    queue_always(h, response.as_bytes());
}

pub fn respond_cursor_color(h: &mut TermHandler) {
    if let Some((r, g, b)) = h.cursor_color {
        let response = format!("\x1b]12;rgb:{:04x}/{:04x}/{:04x}\x07", r, g, b);
        queue_always(h, response.as_bytes());
    }
}

pub fn respond_highlight_bg(h: &mut TermHandler) {
    if let Some((r, g, b)) = h.highlight_bg {
        let response = format!("\x1b]17;rgb:{:04x}/{:04x}/{:04x}\x07", r, g, b);
        queue_always(h, response.as_bytes());
    }
}

pub fn respond_highlight_fg(h: &mut TermHandler) {
    if let Some((r, g, b)) = h.highlight_fg {
        let response = format!("\x1b]19;rgb:{:04x}/{:04x}/{:04x}\x07", r, g, b);
        queue_always(h, response.as_bytes());
    }
}

pub fn respond_decrqm(h: &mut TermHandler, mode: u16) {
    let state = mode::get_state(h, mode);
    let response = format!("\x1b[?{};{}$y", mode, if state { 1 } else { 2 });
    queue(h, response.as_bytes());
}

pub fn respond_color_scheme(h: &mut TermHandler) {
    let v = if h.is_dark_scheme { 1 } else { 2 };
    let response = format!("\x1b[?997;{}n", v);
    queue(h, response.as_bytes());
}

pub fn respond_xtgettcap(h: &mut TermHandler, _params: &[u16]) {
    let response = "\x1bP+rTN;RGBC;AX;XT\x1b\\";
    queue_always(h, response.as_bytes());
}

pub fn respond_decrqss(h: &mut TermHandler, kind: u16) {
    match kind {
        0 => {
            let sgr = &h.sgr;
            let response = format!(
                "\x1bP1$r{};{};{};{};{}m\x1b\\",
                if sgr.flags & FLAG_BOLD != 0 { 1 } else { 0 },
                if sgr.flags & FLAG_ITALIC != 0 { 3 } else { 0 },
                if sgr.flags & FLAG_UNDERLINE != 0 {
                    4
                } else {
                    0
                },
                if sgr.flags & FLAG_BLINK != 0 { 5 } else { 0 },
                if sgr.flags & FLAG_INVERSE != 0 { 7 } else { 0 },
            );
            queue_always(h, response.as_bytes());
        },
        1 => {
            let style = match h.cursor_shape {
                navix_vte::CursorShape::BlinkingBlock => 1,
                navix_vte::CursorShape::SteadyBlock => 2,
                navix_vte::CursorShape::BlinkingUnderline => 3,
                navix_vte::CursorShape::SteadyUnderline => 4,
                navix_vte::CursorShape::BlinkingBar => 5,
                navix_vte::CursorShape::SteadyBar => 6,
                _ => 0,
            };
            let response = format!("\x1bP1$r{} q\x1b\\", style);
            queue_always(h, response.as_bytes());
        },
        2 => {
            let top = h.grid.scroll_region_top + 1;
            let bottom = (h.grid.scroll_region_bottom + 1).min(h.grid.rows);
            let response = format!("\x1bP1$r{};{}r\x1b\\", top, bottom);
            queue_always(h, response.as_bytes());
        },
        3 => {
            let left = h.grid.margin_left + 1;
            let right = h.grid.margin_right + 1;
            let response = format!("\x1bP1$r{};{}s\x1b\\", left, right);
            queue_always(h, response.as_bytes());
        },
        _ => {},
    }
}

pub fn decode_color(_h: &TermHandler, color: u32) -> String {
    if color < 256 {
        format!("RGB:{:03}", color)
    } else {
        let r = ((color >> 16) & 0xff) as u8;
        let g = ((color >> 8) & 0xff) as u8;
        let b = (color & 0xff) as u8;
        format!("rgb:{}/{}:/{}", r, g, b)
    }
}

pub fn parse_rgb(payload: &str) -> Option<(u8, u8, u8)> {
    let parts: Vec<&str> = payload.split('/').collect();
    if parts.len() != 3 {
        let parts: Vec<&str> = payload.split(';').collect();
        if parts.len() == 3 {
            return Some((
                parts.get(0)?.parse().ok()?,
                parts.get(1)?.parse().ok()?,
                parts.get(2)?.parse().ok()?,
            ));
        }
        return None;
    }
    let r = parts[0]
        .trim_start_matches("rgb:")
        .trim_start_matches("rgbi:")
        .parse()
        .ok()?;
    let g = parts[1].trim_start_matches("rgbi:").parse().ok()?;
    let b = parts[2].trim_start_matches("rgbi:").parse().ok()?;
    Some((r, g, b))
}

pub fn apply_palette_color(h: &mut TermHandler, index: usize, r: u8, g: u8, b: u8) {
    if index < 16 {
        h.color_palette[index] = ColorEntry { r, g, b };
    }
}

pub fn reset_palette_color(h: &mut TermHandler, index: usize) {
    if index < 16 {
        h.color_palette[index] = ColorEntry::default();
    }
}
