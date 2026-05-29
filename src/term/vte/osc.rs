use crate::term::vte::{
    handler::{SemanticZone, TermHandler},
    types::OscState,
};

const OSC_BUFFER_MAX: usize = 16 * 1024 * 1024;

pub fn dispatch_start(handler: &mut TermHandler) {
    handler.osc = OscState::default();
}

pub fn dispatch_put(handler: &mut TermHandler, byte: u8) {
    if handler.osc.buf.len() < OSC_BUFFER_MAX {
        handler.osc.buf.push(byte);
    }
}

pub fn dispatch_end(handler: &mut TermHandler) {
    if handler.osc.buf.is_empty() {
        return;
    }
    if let Ok(s) = std::str::from_utf8(&handler.osc.buf)
        && let Some((kind_str, payload)) = s.split_once(';')
        && let Ok(kind) = kind_str.parse::<u16>()
    {
        handler.osc.kind = kind;
        match kind {
            0 | 2 => {
                handler.window_title = payload.to_string();
                handler.icon_name = payload.to_string();
            },
            1 => {
                handler.icon_name = payload.to_string();
            },
            4 => {
                if let Some((index_str, spec)) = payload.split_once(';')
                    && let Ok(index) = index_str.parse::<usize>()
                    && let Some((r, g, b)) = crate::term::vte::response::parse_rgb(spec)
                {
                    crate::term::vte::response::apply_palette_color(handler, index, r, g, b);
                }
            },
            5 => {
                if let Some((r, g, b)) = crate::term::vte::response::parse_rgb(payload) {
                    crate::term::vte::response::apply_palette_color(handler, 0, r, g, b);
                }
            },
            7 => {
                handler.working_dir = Some(payload.to_string());
            },
            8 => {
                let params: Vec<&str> = payload.split(';').collect();
                let url = params.last().copied().unwrap_or("");
                let mut id: Option<&str> = None;
                for param in &params[..params.len().saturating_sub(1)] {
                    if let Some(v) = param.strip_prefix("id=") {
                        id = Some(v);
                        break;
                    }
                }
                if url.is_empty() {
                    handler.current_hyperlink = None;
                    handler.current_hyperlink_id = 0;
                } else {
                    handler.current_hyperlink = Some(url.to_string());
                    let id_str = id.unwrap_or(url);
                    if let Some(&existing_id) = handler.hyperlink_map.get(id_str) {
                        handler.current_hyperlink_id = existing_id;
                    } else {
                        let new_id = handler.next_hyperlink_id;
                        handler.next_hyperlink_id = new_id.wrapping_add(1);
                        handler.hyperlink_map.insert(id_str.to_string(), new_id);
                        handler.current_hyperlink_id = new_id;
                    }
                }
            },
            9 => {
                if let Some(semicolon) = payload.find(';') {
                    let kind = &payload[..semicolon];
                    let body = &payload[semicolon + 1..];
                    handler
                        .notifications
                        .push((kind.to_string(), body.to_string()));
                }
            },
            10 => crate::term::vte::response::respond_color(handler, false),
            11 => crate::term::vte::response::respond_color(handler, true),
            12 => {
                if payload.is_empty() || payload.contains('?') {
                    crate::term::vte::response::respond_cursor_color(handler);
                } else if let Some((r, g, b)) = crate::term::vte::response::parse_rgb(payload) {
                    handler.cursor_color = Some((r, g, b));
                }
            },
            17 => {
                if payload.is_empty() || payload.contains('?') {
                    crate::term::vte::response::respond_highlight_bg(handler);
                } else if let Some((r, g, b)) = crate::term::vte::response::parse_rgb(payload) {
                    handler.highlight_bg = Some((r, g, b));
                }
            },
            19 => {
                if payload.is_empty() || payload.contains('?') {
                    crate::term::vte::response::respond_highlight_fg(handler);
                } else if let Some((r, g, b)) = crate::term::vte::response::parse_rgb(payload) {
                    handler.highlight_fg = Some((r, g, b));
                }
            },
            21 => {},
            22 => {
                handler.mouse_shape = Some(payload.to_string());
            },
            52 => {
                if let Some((prefix, data)) = payload.split_once(';') {
                    match prefix {
                        "c" => {
                            if data.is_empty() || data.contains('?') {
                                handler.queue_response_always(
                                    format!("\x1b]52;c;{}\x07", handler.clipboard_data).as_bytes(),
                                );
                            } else {
                                handler.clipboard_data = TermHandler::decode_base64(data);
                                handler.clipboard_dirty = true;
                            }
                        },
                        "p" => {
                            if data.is_empty() || data.contains('?') {
                                let sel_data = handler.clipboard_selection.as_deref().unwrap_or("");
                                handler.queue_response_always(
                                    format!("\x1b]52;p;{}\x07", sel_data).as_bytes(),
                                );
                            } else {
                                handler.clipboard_selection =
                                    Some(TermHandler::decode_base64(data));
                                handler.clipboard_selection_dirty = true;
                            }
                        },
                        _ => {},
                    }
                }
            },
            66 => {},
            104 => {
                if let Ok(index) = payload.parse::<usize>() {
                    crate::term::vte::response::reset_palette_color(handler, index);
                }
            },
            105 => {},
            110 => crate::term::vte::response::respond_color(handler, false),
            111 => crate::term::vte::response::respond_color(handler, true),
            112 => {
                handler.cursor_color = None;
            },
            113 => {
                crate::term::vte::response::reset_palette_color(handler, 13);
            },
            114 => {
                crate::term::vte::response::reset_palette_color(handler, 14);
            },
            115 => {
                crate::term::vte::response::reset_palette_color(handler, 15);
            },
            116 => {
                crate::term::vte::response::reset_palette_color(handler, 16);
            },
            117 => {
                handler.highlight_bg = None;
            },
            118 => {
                crate::term::vte::response::reset_palette_color(handler, 17);
            },
            119 => {
                handler.highlight_fg = None;
            },
            133 => {
                let semicolon = payload.find(';').unwrap_or(payload.len());
                let sub = payload[..semicolon].parse::<u16>().unwrap_or(0);
                let rest = if semicolon < payload.len() {
                    &payload[semicolon + 1..]
                } else {
                    ""
                };
                match sub {
                    0xa => handler
                        .semantic_zones
                        .push((handler.grid.cursor_row, SemanticZone::PromptStart)),
                    0xb => handler
                        .semantic_zones
                        .push((handler.grid.cursor_row, SemanticZone::CommandStart)),
                    0xc => handler
                        .semantic_zones
                        .push((handler.grid.cursor_row, SemanticZone::CommandExecuted)),
                    0xd => handler
                        .semantic_zones
                        .push((handler.grid.cursor_row, SemanticZone::CommandFinished)),
                    0 if !rest.is_empty() => {
                        handler.window_title = rest.to_string();
                    },
                    _ => {},
                }
            },
            1337 => {},
            _ => {},
        }
    }
    handler.osc.buf.clear();
}
