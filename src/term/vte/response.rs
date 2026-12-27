use std::fmt::Write;

use crate::term::{
    scrollback,
    vte::{
        handler::TermHandler,
        mode,
        types::{ColorEntry, PendingResponse},
    },
};

// Batch capability probes (e.g. XTGETTCAP over all terminfo entries) can
// enqueue hundreds of replies before the next read; keep ample headroom.
const RESPONSE_QUEUE_CAP: usize = 1024;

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
        queue(handler, b"\x1b[?62;22;52c");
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
    let response = format!("\x1bP>|navix {}\x1b\\", env!("CARGO_PKG_VERSION"));
    queue(handler, response.as_bytes());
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
    handler.color.sync_theme();
    let kind = if bg { 11 } else { 10 };
    // OSC 10/11 query the terminal's *default* foreground/background colors
    // (used by TUI apps like OpenCode/Neovim/lazygit to detect dark vs light
    // themes), never the transient SGR cell attributes.
    let (r, g, b) = if bg {
        handler.color.default_bg
    } else {
        handler.color.default_fg
    };
    let response = format!(
        "\x1b]{};rgb:{:04x}/{:04x}/{:04x}\x07",
        kind,
        scale16(r),
        scale16(g),
        scale16(b),
    );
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
                | 5522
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
    handler.color.sync_theme();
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
            // DECRQSS SGR replies use SGR parameter syntax (including
            // colon-delimited truecolor values), not OSC `rgb:` notation.
            let mut params = Vec::<String>::with_capacity(16);
            params.push("0".to_owned());
            for (flag, code) in [
                (scrollback::FLAG_BOLD, "1"),
                (scrollback::FLAG_DIM, "2"),
                (scrollback::FLAG_ITALIC, "3"),
                (scrollback::FLAG_BLINK, "5"),
                (scrollback::FLAG_RAPID_BLINK, "6"),
                (scrollback::FLAG_INVERSE, "7"),
                (scrollback::FLAG_HIDDEN, "8"),
                (scrollback::FLAG_STRIKETHROUGH, "9"),
                (scrollback::FLAG_FRAMED, "51"),
                (scrollback::FLAG_ENCIRCLED, "52"),
                (scrollback::FLAG_OVERLINED, "53"),
            ] {
                if sgr.flags & flag != 0 {
                    params.push(code.to_owned());
                }
            }
            if sgr.flags & scrollback::FLAG_CURLY_UNDERLINE != 0 {
                params.push("4:3".to_owned());
            } else if sgr.flags & scrollback::FLAG_DOTTED_UNDERLINE != 0 {
                params.push("4:4".to_owned());
            } else if sgr.flags & scrollback::FLAG_DASHED_UNDERLINE != 0 {
                params.push("4:5".to_owned());
            } else if sgr.flags & scrollback::FLAG_DOUBLE_UNDERLINE != 0 {
                params.push("4:2".to_owned());
            } else if sgr.flags & scrollback::FLAG_UNDERLINE != 0 {
                params.push("4".to_owned());
            }
            if let Some(color) = encode_sgr_color(sgr.fg, 38) {
                params.push(color);
            }
            if let Some(color) = encode_sgr_color(sgr.bg, 48) {
                params.push(color);
            }
            if let Some(color) = encode_sgr_color(sgr.underline_color, 58) {
                params.push(color);
            }
            let response = format!("\x1bP1$r{}m\x1b\\", params.join(";"));
            queue_always(handler, response.as_bytes());
        },
        1 => {
            let style = match handler.cursor.shape {
                navix_vte::CursorShape::BlinkingBlock => 1,
                navix_vte::CursorShape::SteadyBlock => 2,
                navix_vte::CursorShape::BlinkingUnderline => 3,
                navix_vte::CursorShape::SteadyUnderline => 4,
                navix_vte::CursorShape::BlinkingBar => 5,
                navix_vte::CursorShape::SteadyBar => 6,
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

fn encode_sgr_color(color: u32, base: u8) -> Option<String> {
    if color == 0 {
        return None;
    }
    if color <= 256 {
        let index = (color - 1) as u8;
        return Some(format!("{base}:5:{index}"));
    }
    let r = ((color >> 24) & 0xff) as u8;
    let g = ((color >> 16) & 0xff) as u8;
    let b = ((color >> 8) & 0xff) as u8;
    Some(format!("{base}:2::{r}:{g}:{b}"))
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
