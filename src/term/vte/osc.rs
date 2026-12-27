use std::sync::atomic::Ordering;

use crate::term::vte::{handler::TermHandler, state::SemanticZone, types::OscState};

const OSC_BUFFER_MAX: usize = 16 * 1024 * 1024;

pub fn dispatch_start(handler: &mut TermHandler) {
    handler.parser.osc = OscState::default();
}

pub fn dispatch_put(handler: &mut TermHandler, byte: u8) {
    if handler.parser.osc.buf.len() < OSC_BUFFER_MAX {
        handler.parser.osc.buf.push(byte);
    }
}

pub fn dispatch_end(handler: &mut TermHandler) {
    if handler.parser.osc.buf.is_empty() {
        return;
    }
    if let Ok(s) = std::str::from_utf8(&handler.parser.osc.buf)
        && let Some((kind_str, payload)) = s.split_once(';')
        && let Ok(kind) = kind_str.parse::<u16>()
    {
        handler.parser.osc.kind = kind;
        match kind {
            0 => {
                handler.window.title = payload.to_string();
                handler.window.icon_name = payload.to_string();
            },
            1 => {
                handler.window.icon_name = payload.to_string();
            },
            2 => {
                handler.window.title = payload.to_string();
            },
            4 => {
                let pairs: Vec<(usize, String)> = {
                    let mut out = Vec::new();
                    let mut parts = payload.split(';');
                    while let (Some(idx_s), Some(spec)) = (parts.next(), parts.next()) {
                        if let Ok(index) = idx_s.parse::<usize>() {
                            out.push((index, spec.to_owned()));
                        }
                    }
                    out
                };
                handler.color.sync_theme();
                for (index, spec) in pairs {
                    if spec == "?" {
                        if index < 256 {
                            let c = &handler.color.palette[index];
                            let resp = format!(
                                "\x1b]4;{};rgb:{:04x}/{:04x}/{:04x}\x07",
                                index,
                                (c.r as u16) * 0x0101,
                                (c.g as u16) * 0x0101,
                                (c.b as u16) * 0x0101,
                            );
                            handler.queue_response_always(resp.as_bytes());
                        }
                    } else if let Some((r, g, b)) = crate::term::vte::response::parse_rgb(&spec) {
                        crate::term::vte::response::apply_palette_color(handler, index, r, g, b);
                    }
                }
            },
            5 => {
                if let Some((r, g, b)) = crate::term::vte::response::parse_rgb(payload) {
                    crate::term::vte::response::apply_palette_color(handler, 0, r, g, b);
                }
            },
            7 => {
                handler.shell.working_dir = Some(payload.to_string());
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
                    handler.hyperlink.current = None;
                    handler.hyperlink.current_id = 0;
                } else {
                    handler.hyperlink.current = Some(url.to_string());
                    let id_str = id.unwrap_or(url);
                    if let Some(&existing_id) = handler.hyperlink.map.get(id_str) {
                        handler.hyperlink.current_id = existing_id;
                        handler.hyperlink.urls.insert(existing_id, url.to_string());
                    } else {
                        let new_id = handler.hyperlink.next_id;
                        handler.hyperlink.next_id = new_id.wrapping_add(1);
                        handler.hyperlink.map.insert(id_str.to_string(), new_id);
                        handler.hyperlink.urls.insert(new_id, url.to_string());
                        handler.hyperlink.current_id = new_id;
                    }
                }
            },
            9 => {
                // OSC 9;4 is the ConEmu/Windows Terminal progress bar protocol:
                //   OSC 9 ; 4 ; <state> [; <progress>] <ST>
                // States:
                //   0 = hidden/clear
                //   1 = normal (0..=100)
                //   2 = error (0..=100)
                //   3 = indeterminate / pulsing
                //   4 = paused / warning (0..=100)
                if let Some(rest) = payload.strip_prefix("4;") {
                    let mut parts = rest.split(';');
                    let Some(state_str) = parts.next() else {
                        return;
                    };
                    let Ok(state) = state_str.trim().parse::<u8>() else {
                        return;
                    };
                    match state {
                        0 => {
                            handler.shell.progress = None;
                        },
                        3 => {
                            handler.shell.progress = Some((3, 0));
                        },
                        1 | 2 | 4 => {
                            let prev = handler.shell.progress.map(|(_, p)| p).unwrap_or(0);
                            let progress = match parts.next() {
                                Some(s) if !s.trim().is_empty() => match s.trim().parse::<u16>() {
                                    Ok(v) => v.min(100) as u8,
                                    Err(_) => return,
                                },
                                _ => prev,
                            };
                            handler.shell.progress = Some((state, progress));
                        },
                        _ => {},
                    }
                } else if !payload.trim().is_empty() {
                    // iTerm2 desktop notification: `OSC 9 ; <body> ST`
                    push_notification(&mut handler.shell, "Navix".to_owned(), payload.to_owned());
                }
            },
            99 => {
                // Kitty Desktop Notification protocol:
                //   `OSC 99 ; [k=v:k=v:...] ; <payload> ST`
                handle_kitty_notification(&mut handler.shell, payload);
            },
            10 => {
                if payload.is_empty() || payload.contains('?') {
                    crate::term::vte::response::respond_color(handler, false);
                } else if let Some(rgb) = crate::term::vte::response::parse_rgb(payload) {
                    handler.color.default_fg = rgb;
                }
            },
            11 => {
                if payload.is_empty() || payload.contains('?') {
                    crate::term::vte::response::respond_color(handler, true);
                } else if let Some((r, g, b)) = crate::term::vte::response::parse_rgb(payload) {
                    handler.color.default_bg = (r, g, b);
                    // Derive dark/light scheme from relative luminance.
                    let luma = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
                    handler.color.is_dark_scheme = luma < 128.0;
                }
            },
            12 => {
                if payload.is_empty() || payload.contains('?') {
                    crate::term::vte::response::respond_cursor_color(handler);
                } else if let Some((r, g, b)) = crate::term::vte::response::parse_rgb(payload) {
                    handler.cursor.color = Some((r, g, b));
                }
            },
            17 => {
                if payload.is_empty() || payload.contains('?') {
                    crate::term::vte::response::respond_highlight_bg(handler);
                } else if let Some((r, g, b)) = crate::term::vte::response::parse_rgb(payload) {
                    handler.color.highlight_bg = Some((r, g, b));
                }
            },
            19 => {
                if payload.is_empty() || payload.contains('?') {
                    crate::term::vte::response::respond_highlight_fg(handler);
                } else if let Some((r, g, b)) = crate::term::vte::response::parse_rgb(payload) {
                    handler.color.highlight_fg = Some((r, g, b));
                }
            },
            21 => {},
            22 => {
                // OSC 22 — Kitty / Ghostty Mouse Pointer Shape protocol:
                //   >shape : push current shape and set `shape`
                //   <      : pop previous shape from stack
                //   =shape : replace current shape (or bare `shape`)
                //   ""     : reset to default
                if let Some(rest) = payload.strip_prefix('>') {
                    if handler.mouse.shape_stack.len() < 64 {
                        handler.mouse.shape_stack.push(handler.mouse.shape.clone());
                    }
                    let name = rest.trim();
                    handler.mouse.shape = (!name.is_empty()).then(|| name.to_owned());
                } else if payload == "<" {
                    handler.mouse.shape = handler.mouse.shape_stack.pop().flatten();
                } else {
                    let name = payload.strip_prefix('=').unwrap_or(payload).trim();
                    handler.mouse.shape = (!name.is_empty()).then(|| name.to_owned());
                }
            },
            52 => {
                if let Some((prefix, data)) = payload.split_once(';') {
                    let targets_clipboard = prefix.is_empty() || prefix.contains('c');
                    let targets_primary = prefix.contains('p');
                    let is_query = data.is_empty() || data.contains('?');
                    let decoded = (!is_query).then(|| TermHandler::decode_base64(data));
                    if targets_clipboard {
                        if let Some(ref text) = decoded {
                            handler.clipboard.data = text.clone();
                            handler.clipboard.dirty = true;
                            *handler
                                .grid
                                .state
                                .scrollback
                                .clipboard_data
                                .lock()
                                .unwrap_or_else(|e| e.into_inner()) = text.clone();
                            handler
                                .grid
                                .state
                                .scrollback
                                .clipboard_pending
                                .store(true, Ordering::Release);
                        } else {
                            let encoded = base64_encode(handler.clipboard.data.as_bytes());
                            handler.queue_response_always(
                                format!("\x1b]52;c;{}\x07", encoded).as_bytes(),
                            );
                        }
                    }
                    if targets_primary {
                        if let Some(text) = decoded {
                            handler.clipboard.selection = Some(text);
                            handler.clipboard.selection_dirty = true;
                        } else {
                            let sel_data = handler.clipboard.selection.as_deref().unwrap_or("");
                            let encoded = base64_encode(sel_data.as_bytes());
                            handler.queue_response_always(
                                format!("\x1b]52;p;{}\x07", encoded).as_bytes(),
                            );
                        }
                    }
                }
            },
            66 => {},
            104 => {
                if payload.is_empty() {
                    handler.color.palette = crate::term::vte::state::ColorState::xterm_palette();
                } else {
                    let indices: Vec<usize> = payload
                        .split(';')
                        .filter_map(|part| part.parse::<usize>().ok())
                        .collect();
                    for index in indices {
                        crate::term::vte::response::reset_palette_color(handler, index);
                    }
                }
            },
            105 => {},
            110 => {
                handler.sgr.fg = 0;
            },
            111 => {
                handler.sgr.bg = 0;
                handler.grid.set_erase_bg(0);
            },
            112 => {
                handler.cursor.color = None;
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
                handler.color.highlight_bg = None;
            },
            118 => {
                crate::term::vte::response::reset_palette_color(handler, 17);
            },
            119 => {
                handler.color.highlight_fg = None;
            },
            133 => {
                let semicolon = payload.find(';').unwrap_or(payload.len());
                let sub = &payload[..semicolon];
                let rest = if semicolon < payload.len() {
                    &payload[semicolon + 1..]
                } else {
                    ""
                };
                match sub {
                    "A" | "P" => {
                        handler.grid.prompt_seen = true;
                        let mut is_secondary = false;
                        let mut redraw = true;
                        for opt in rest.split(';').filter(|s| !s.is_empty()) {
                            if let Some((k, v)) = opt.split_once('=') {
                                match k {
                                    "k" if v == "s" || v == "c" => is_secondary = true,
                                    "redraw" if v == "0" || v == "false" || v == "no" => {
                                        redraw = false;
                                    },
                                    _ => {},
                                }
                            }
                        }
                        handler
                            .shell
                            .semantic_zones
                            .push((handler.grid.cursor.row, SemanticZone::PromptStart));
                        if !is_secondary || !handler.grid.prompt_active {
                            handler.grid.prompt_active = true;
                            handler.grid.prompt_redraw = redraw;
                            handler.grid.clear_prompt_start();
                            handler.grid.prompt_pending_start = true;
                        }
                    },
                    "B" => {
                        handler
                            .shell
                            .semantic_zones
                            .push((handler.grid.cursor.row, SemanticZone::CommandStart));
                        handler.grid.prompt_pending_start = false;
                    },
                    "C" => {
                        handler
                            .shell
                            .semantic_zones
                            .push((handler.grid.cursor.row, SemanticZone::CommandExecuted));
                        handler.grid.prompt_active = false;
                        handler.grid.clear_prompt_start();
                        handler.grid.prompt_pending_start = false;
                    },
                    "D" => {
                        handler
                            .shell
                            .semantic_zones
                            .push((handler.grid.cursor.row, SemanticZone::CommandFinished));
                        handler.grid.prompt_active = false;
                        handler.grid.clear_prompt_start();
                        handler.grid.prompt_pending_start = false;
                        // Reset any mouse tracking left dangling by an exited or crashed
                        // foreground child (e.g., pager/git log) before the shell prompt
                        // begins reading input.
                        if !handler.grid.is_alt {
                            handler.mouse.tracking_mode = 0;
                            handler.mouse.encoding = 0;
                            handler.modes &= !crate::term::vte::types::MODE_SGR_PIXELS;
                        }
                    },
                    _ => {},
                }
            },
            777 => {
                // rxvt / VTE / Ghostty notification: `OSC 777 ; notify ; <title> ; <body> ST`
                if let Some(rest) = payload.strip_prefix("notify;") {
                    let (title, body) = rest.split_once(';').unwrap_or((rest, ""));
                    push_notification(&mut handler.shell, title.to_owned(), body.to_owned());
                }
            },
            1337 => {},
            _ => {},
        }
    }
    handler.parser.osc.buf.clear();
}

const MAX_QUEUED_NOTIFICATIONS: usize = 16;

fn push_notification(shell: &mut crate::term::vte::state::ShellState, title: String, body: String) {
    if shell.notifications.len() < MAX_QUEUED_NOTIFICATIONS {
        shell.notifications.push((title, body));
    }
}

fn handle_kitty_notification(shell: &mut crate::term::vte::state::ShellState, payload: &str) {
    let (meta, raw_data) = payload.split_once(';').unwrap_or(("", payload));

    let mut id = "";
    let mut part = "title";
    let mut done = true;
    let mut is_base64 = false;

    for kv in meta.split(':').filter(|s| !s.is_empty()) {
        if let Some((k, v)) = kv.split_once('=') {
            match k {
                "i" => id = v,
                "p" => part = v,
                "d" => done = v != "0",
                "e" => is_base64 = v == "1",
                _ => {},
            }
        }
    }

    // Only assemble text title/body parts; ignore icon/close/query metadata.
    if part != "title" && part != "body" {
        return;
    }

    let decoded = if is_base64 {
        crate::term::vte::csi::base64_decode(raw_data)
    } else {
        raw_data.to_owned()
    };

    let (mut cur_id, mut cur_title, mut cur_body) = match shell.pending_kitty_notify.take() {
        Some((pid, pt, pb)) if pid == id => (pid, pt, pb),
        _ => (id.to_owned(), String::new(), String::new()),
    };

    if part == "body" {
        cur_body.push_str(&decoded);
    } else {
        cur_title.push_str(&decoded);
    }

    if done {
        if !cur_title.is_empty() || !cur_body.is_empty() {
            let title = if cur_title.is_empty() {
                "Navix".to_owned()
            } else {
                cur_title
            };
            push_notification(shell, title, cur_body);
        }
    } else {
        cur_id.truncate(64);
        shell.pending_kitty_notify = Some((cur_id, cur_title, cur_body));
    }
}

fn base64_encode(input: &[u8]) -> String {
    const CHARS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(CHARS[((n >> 18) & 0x3f) as usize] as char);
        out.push(CHARS[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(CHARS[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(CHARS[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}
