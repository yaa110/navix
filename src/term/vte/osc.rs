use crate::term::vte::{handler::TermHandler, types::OscState};

pub fn dispatch_start(h: &mut TermHandler) {
    h.osc = OscState::default();
}

pub fn dispatch_put(h: &mut TermHandler, byte: u8) {
    h.osc.buf.push(byte);
}

pub fn dispatch_end(h: &mut TermHandler) {
    let data = std::mem::take(&mut h.osc.buf);
    if data.is_empty() {
        return;
    }
    if let Ok(s) = std::str::from_utf8(&data)
        && let Some((kind_str, payload)) = s.split_once(';')
        && let Ok(kind) = kind_str.parse::<u16>()
    {
        match kind {
            0 | 2 => {
                h.window_title = payload.to_string();
                h.icon_name = payload.to_string();
            },
            1 => {
                h.icon_name = payload.to_string();
            },
            4 => {
                let parts: Vec<&str> = payload.split(';').collect();
                if parts.len() >= 4
                    && let Ok(index) = parts[0].parse::<usize>()
                    && let Ok(r) = parts[1].parse::<u8>()
                    && let Ok(g) = parts[2].parse::<u8>()
                    && let Ok(b) = parts[3].parse::<u8>()
                {
                    crate::term::vte::response::apply_palette_color(h, index, r, g, b);
                }
            },
            5 => {
                if let Some((r, g, b)) = crate::term::vte::response::parse_rgb(payload) {
                    crate::term::vte::response::apply_palette_color(h, 0, r, g, b);
                }
            },
            7 => {},
            8 => {
                if payload.is_empty() {
                    h.current_hyperlink = None;
                } else {
                    h.current_hyperlink = Some(payload.to_string());
                }
            },
            9 => {
                let semicolon = payload.find(';').unwrap_or(payload.len());
                let sub = payload[..semicolon].parse::<u16>().unwrap_or(0);
                match sub {
                    0 => {},
                    3 => {},
                    4 => {},
                    _ => {},
                }
            },
            10 => crate::term::vte::response::respond_color(h, false),
            11 => crate::term::vte::response::respond_color(h, true),
            12 => {
                if payload.is_empty() || payload.contains('?') {
                    crate::term::vte::response::respond_cursor_color(h);
                } else if let Some((r, g, b)) = crate::term::vte::response::parse_rgb(payload) {
                    h.cursor_color = Some((r, g, b));
                }
            },
            17 => {
                if payload.is_empty() || payload.contains('?') {
                    crate::term::vte::response::respond_highlight_bg(h);
                } else if let Some((r, g, b)) = crate::term::vte::response::parse_rgb(payload) {
                    h.highlight_bg = Some((r, g, b));
                }
            },
            19 => {
                if payload.is_empty() || payload.contains('?') {
                    crate::term::vte::response::respond_highlight_fg(h);
                } else if let Some((r, g, b)) = crate::term::vte::response::parse_rgb(payload) {
                    h.highlight_fg = Some((r, g, b));
                }
            },
            21 => {},
            22 => {
                h.mouse_shape = Some(payload.to_string());
            },
            52 => {
                if let Some((prefix, data)) = payload.split_once(';') {
                    if prefix == "c" {
                        if data.is_empty() || data.contains('?') {
                            h.queue_response_always(
                                format!("\x1b]52;c;{}\x07", h.clipboard_data).as_bytes(),
                            );
                        } else {
                            h.clipboard_data = TermHandler::decode_base64(data);
                            let _ = arboard::Clipboard::new()
                                .and_then(|mut c| c.set_text(&h.clipboard_data));
                            h.queue_response_always(b"\x1b]52;c;\x07");
                        }
                    }
                }
            },
            66 => {},
            104 => {
                if let Ok(index) = payload.parse::<usize>() {
                    crate::term::vte::response::reset_palette_color(h, index);
                }
            },
            105 => {},
            110 => crate::term::vte::response::respond_color(h, false),
            111 => crate::term::vte::response::respond_color(h, true),
            112 => {
                h.cursor_color = None;
            },
            113 => {},
            114 => {},
            115 => {},
            116 => {},
            117 => {
                h.highlight_bg = None;
            },
            118 => {},
            119 => {
                h.highlight_fg = None;
            },
            133 => {
                let marker = format!("\x1b]133;{}\x07", payload);
                h.shell_markers.push((h.grid.cursor_row, marker));
            },
            1337 => {},
            _ => {},
        }
    }
}
