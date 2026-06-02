use zepix_vte::CursorShape;

use crate::term::vte::{
    handler::TermHandler,
    mode, print, response, sgr,
    types::{
        MODE_APP_CURSOR, MODE_DECSACE_EXTENT, MODE_LR_MARGIN, MODE_ORIGIN, MODE_PROTECT, SavedMode,
        SavedState,
    },
};

pub fn dispatch(
    handler: &mut TermHandler,
    params: &[u16],
    subparams: u32,
    intermediates: &[u8],
    final_byte: char,
) {
    match final_byte {
        'm' => {
            if !intermediates.is_empty() {
                if intermediates[0] == b'>' {
                    modify_other_keys(handler, params);
                } else if intermediates[0] == b'?' && params.first() == Some(&4) {
                    let level = match handler.keyboard.modify_other_keys {
                        zepix_vte::ModifyOtherKeys::Off => 0u16,
                        zepix_vte::ModifyOtherKeys::CursorKeys => 1,
                        zepix_vte::ModifyOtherKeys::FunctionKeys => 2,
                        zepix_vte::ModifyOtherKeys::OtherKeysAll => 4,
                        zepix_vte::ModifyOtherKeys::OtherKeysNumeric => 4,
                    };
                    let sub = if matches!(
                        handler.keyboard.modify_other_keys,
                        zepix_vte::ModifyOtherKeys::OtherKeysNumeric
                    ) {
                        2
                    } else {
                        0
                    };
                    let response = format!("\x1b[?4;{};{}m", level, sub);
                    handler.queue_response(response.as_bytes());
                }
            } else {
                sgr::apply(handler, params, subparams);
            }
        },
        'A' => handler.grid.move_cursor_up(param_or(params, 0, 1) as usize),
        'B' => handler
            .grid
            .move_cursor_down(param_or(params, 0, 1) as usize),
        'C' => handler
            .grid
            .move_cursor_forward(param_or(params, 0, 1) as usize),
        'D' => handler
            .grid
            .move_cursor_backward(param_or(params, 0, 1) as usize),
        'E' => {
            handler
                .grid
                .move_cursor_down(param_or(params, 0, 1) as usize);
            handler.grid.carriage_return();
        },
        'F' => {
            handler.grid.move_cursor_up(param_or(params, 0, 1) as usize);
            handler.grid.carriage_return();
        },
        'G' => {
            let col = param_or(params, 0, 1).saturating_sub(1);
            handler.grid.move_cursor_col(col as usize);
        },
        'H' | 'f' => {
            let row = param_or(params, 0, 1).saturating_sub(1);
            let col = param_or(params, 1, 1).saturating_sub(1);
            if handler.modes & MODE_ORIGIN != 0 {
                handler
                    .grid
                    .move_cursor_row(handler.grid.scroll_region_top + row as usize);
            } else {
                handler.grid.move_cursor_row(row as usize);
            }
            handler.grid.move_cursor_col(col as usize);
        },
        'J' => {
            if !intermediates.is_empty() && intermediates[0] == b'?' {
                handler.modes |= MODE_PROTECT;
            }
            handler.grid.erase_display(param_or(params, 0, 0));
            if handler.modes & MODE_PROTECT != 0 {
                handler.modes &= !MODE_PROTECT;
            }
        },
        'K' => {
            if !intermediates.is_empty() && intermediates[0] == b'?' {
                handler.modes |= MODE_PROTECT;
            }
            handler.grid.erase_line(param_or(params, 0, 0));
            if handler.modes & MODE_PROTECT != 0 {
                handler.modes &= !MODE_PROTECT;
            }
        },
        'L' => handler.grid.insert_lines(param_or(params, 0, 1) as usize),
        'M' => handler.grid.delete_lines(param_or(params, 0, 1) as usize),
        'P' => handler.grid.delete_chars(param_or(params, 0, 1) as usize),
        '@' => handler.grid.insert_chars(param_or(params, 0, 1) as usize),
        'X' => handler.grid.erase_chars(param_or(params, 0, 1) as usize),
        'W' => {
            let mode = param_or(params, 0, 0);
            match mode {
                0 => handler.grid.tab_set(),
                2 => handler.grid.tab_clear(0),
                5 => handler.grid.tab_clear(3),
                _ => {},
            }
        },
        'S' => handler.grid.scroll_up(param_or(params, 0, 1) as usize),
        'T' => {
            if params.is_empty() || params[0] == 0 {
                handler.grid.scroll_down(1);
            } else {
                handler.grid.scroll_down(params[0] as usize);
            }
        },
        'b' => {
            let n = param_or(params, 0, 1).max(1) as usize;
            let ch = handler.last_char;
            for _ in 0..n {
                print::dispatch_print(handler, ch);
            }
        },
        'd' => {
            let row = param_or(params, 0, 1).saturating_sub(1);
            handler.grid.move_cursor_row(row as usize);
        },
        'e' => handler
            .grid
            .move_cursor_down(param_or(params, 0, 1) as usize),
        'a' => handler
            .grid
            .move_cursor_forward(param_or(params, 0, 1) as usize),
        'Z' => {
            let n = param_or(params, 0, 1).max(1) as usize;
            for _ in 0..n {
                handler.grid.tab_prev();
            }
        },
        'I' => {
            let n = param_or(params, 0, 1).max(1) as usize;
            for _ in 0..n {
                handler.grid.tab_next();
            }
        },
        'g' => handler.grid.tab_clear(param_or(params, 0, 0)),
        'h' => {
            for &p in params {
                if intermediates.is_empty() || intermediates[0] == b'?' {
                    mode::set(handler, p, true);
                } else if p == 1 {
                    handler.modes |= MODE_APP_CURSOR;
                }
            }
        },
        'l' => {
            for &p in params {
                if intermediates.is_empty() || intermediates[0] == b'?' {
                    mode::set(handler, p, false);
                } else if p == 1 {
                    handler.modes &= !MODE_APP_CURSOR;
                }
            }
        },
        'n' => {
            if !intermediates.is_empty() {
                if intermediates[0] == b'>' {
                    for &p in params {
                        if p == 6 {
                            let r = format!("\x1b[>{};{}n", handler.grid.rows, handler.grid.cols);
                            handler.queue_response(r.as_bytes());
                        }
                    }
                    return;
                }
                if intermediates[0] == b'?' {
                    for &p in params {
                        match p {
                            6 => {
                                let row = handler.grid.cursor_row + 1;
                                let col = handler.grid.cursor_col + 1;
                                let r = format!("\x1b[?{};{};1n", row, col);
                                handler.queue_response(r.as_bytes());
                            },
                            996 | 997 => response::respond_color_scheme(handler),
                            _ => {},
                        }
                    }
                    return;
                }
            }
            match param_or(params, 0, 0) {
                5 => response::respond_dsr(handler, 5),
                6 => response::respond_dsr(handler, 6),
                _ => {},
            }
        },
        'c' => {
            if !intermediates.is_empty() {
                if intermediates[0] == b'>' {
                    response::respond_da2(handler);
                } else if intermediates[0] == b'=' {
                    response::respond_da3(handler);
                }
            } else if param_or(params, 0, 0) == 0 {
                response::respond_da(handler, true);
            }
        },
        'q' if !intermediates.is_empty() => match intermediates[0] {
            b' ' => {
                handler.cursor.shape = match param_or(params, 0, 0) {
                    0 | 1 => CursorShape::BlinkingBlock,
                    2 => CursorShape::SteadyBlock,
                    3 => CursorShape::BlinkingUnderline,
                    4 => CursorShape::SteadyUnderline,
                    5 => CursorShape::BlinkingBar,
                    6 => CursorShape::SteadyBar,
                    _ => CursorShape::Default,
                };
            },
            b'>' => response::respond_xtversion(handler),
            b'"' => {
                if param_or(params, 0, 0) > 0 {
                    handler.modes |= MODE_PROTECT;
                } else {
                    handler.modes &= !MODE_PROTECT;
                }
            },
            _ => {},
        },
        'p' if !intermediates.is_empty() => match intermediates[0] {
            b'$' => {
                for &mode in params {
                    response::respond_decrqm(handler, mode);
                }
            },
            b'"' => {
                if param_or(params, 0, 0) == 1 {
                    handler.modes |= MODE_DECSACE_EXTENT;
                } else {
                    handler.modes &= !MODE_DECSACE_EXTENT;
                }
            },
            b'!' => {
                handler.soft_reset();
            },
            _ => {},
        },
        'x' if !intermediates.is_empty() && intermediates[0] == b'$' => {
            let ch = params.first().copied().unwrap_or(32) as u8 as char;
            let top = param_or(params, 1, 1).saturating_sub(1) as usize;
            let left = param_or(params, 2, 1).saturating_sub(1) as usize;
            let bottom =
                param_or(params, 3, handler.grid.active_rows() as u16).saturating_sub(1) as usize;
            let right = param_or(params, 4, handler.grid.cols as u16).saturating_sub(1) as usize;
            handler.grid.rect_fill(ch, top, left, bottom, right);
        },
        'z' if !intermediates.is_empty() && intermediates[0] == b'$' => {
            let top = param_or(params, 0, 1).saturating_sub(1) as usize;
            let left = param_or(params, 1, 1).saturating_sub(1) as usize;
            let bottom =
                param_or(params, 2, handler.grid.active_rows() as u16).saturating_sub(1) as usize;
            let right = param_or(params, 3, handler.grid.cols as u16).saturating_sub(1) as usize;
            handler.grid.rect_fill(' ', top, left, bottom, right);
        },
        '{' if !intermediates.is_empty() && intermediates[0] == b'$' => {
            let top = param_or(params, 0, 1).saturating_sub(1) as usize;
            let left = param_or(params, 1, 1).saturating_sub(1) as usize;
            let bottom =
                param_or(params, 2, handler.grid.active_rows() as u16).saturating_sub(1) as usize;
            let right = param_or(params, 3, handler.grid.cols as u16).saturating_sub(1) as usize;
            handler.grid.rect_fill(' ', top, left, bottom, right);
        },
        'v' if !intermediates.is_empty() && intermediates[0] == b'$' => {
            let src_t = param_or(params, 0, 1).saturating_sub(1) as usize;
            let src_l = param_or(params, 1, 1).saturating_sub(1) as usize;
            let src_b =
                param_or(params, 2, handler.grid.active_rows() as u16).saturating_sub(1) as usize;
            let src_r = param_or(params, 3, handler.grid.cols as u16).saturating_sub(1) as usize;
            let dst_t = param_or(params, 4, 1).saturating_sub(1) as usize;
            let dst_l = param_or(params, 5, 1).saturating_sub(1) as usize;
            handler
                .grid
                .rect_copy(src_t, src_l, src_b, src_r, dst_t, dst_l);
        },
        'r' => {
            if !intermediates.is_empty() {
                match intermediates[0] {
                    b'$' => {
                        let top = param_or(params, 0, 1).saturating_sub(1) as usize;
                        let left = param_or(params, 1, 1).saturating_sub(1) as usize;
                        let bottom = param_or(params, 2, handler.grid.active_rows() as u16)
                            .saturating_sub(1) as usize;
                        let right = param_or(params, 3, handler.grid.cols as u16).saturating_sub(1)
                            as usize;
                        handler.modes |= MODE_LR_MARGIN;
                        handler.grid.set_margins(left, right);
                        handler.grid.set_scroll_region(top, bottom);
                    },
                    _ => {
                        for &mode in params {
                            if let Some(idx) =
                                handler.saved_modes.iter().position(|m| m.mode == mode)
                            {
                                handler.saved_modes.remove(idx);
                            }
                            mode::set(handler, mode, false);
                        }
                    },
                }
            } else {
                let top = param_or(params, 0, 1).saturating_sub(1);
                let bottom =
                    param_or(params, 1, handler.grid.active_rows() as u16).saturating_sub(1);
                handler
                    .grid
                    .set_scroll_region(top as usize, bottom as usize);
                handler.grid.move_cursor_col(0);
                handler.grid.move_cursor_row(0);
            }
        },
        's' => {
            if !intermediates.is_empty() {
                match intermediates[0] {
                    b'?' => {
                        for &mode in params {
                            handler.saved_modes.push(SavedMode {
                                mode,
                                state: mode::get_state(handler, mode),
                            });
                            mode::set(handler, mode, false);
                        }
                    },
                    b'>' => {
                        handler.mouse.encoding = if param_or(params, 0, 0) >= 1 { 1 } else { 0 };
                    },
                    _ => {},
                }
            } else {
                if handler.modes & MODE_LR_MARGIN != 0 {
                    let left = param_or(params, 0, 1).saturating_sub(1) as usize;
                    let right =
                        param_or(params, 1, handler.grid.cols as u16).saturating_sub(1) as usize;
                    handler.grid.set_margins(left, right);
                }
                handler.saved.push(SavedState {
                    col: handler.grid.cursor_col,
                    row: handler.grid.cursor_row,
                    sgr: handler.sgr.clone(),
                });
                handler.grid.save_cursor();
            }
        },
        'u' => {
            if !intermediates.is_empty() {
                match intermediates[0] {
                    b'>' => {
                        handler.keyboard.kitty_keyboard.push_flags();
                    },
                    b'<' => {
                        handler.keyboard.kitty_keyboard.pop_flags();
                    },
                    b'?' => {
                        let bits = handler.keyboard.kitty_keyboard.flags.to_bits();
                        let r = format!("\x1b[?{}u", bits);
                        handler.queue_response(r.as_bytes());
                    },
                    _ => {},
                }
            } else if !params.is_empty() && params[0] == 1 {
                let op = param_or(params, 1, 1);
                handler
                    .keyboard
                    .kitty_keyboard
                    .set_flags(op as u8, param_or(params, 2, 0) as u8);
            } else {
                if let Some(s) = handler.saved.pop() {
                    handler.sgr = s.sgr;
                    handler.grid.cursor_col = s.col;
                    handler.grid.cursor_row = s.row;
                }
                handler.grid.restore_cursor();
            }
        },
        't' => {
            let cmd = param_or(params, 0, 0);
            match cmd {
                14 => {
                    let r = format!(
                        "\x1b[4;{};{}t",
                        handler.grid.rows, handler.grid.cell_height as u16
                    );
                    handler.queue_response(r.as_bytes());
                },
                16 => {
                    let r = format!(
                        "\x1b[6;{};{}t",
                        handler.cell_width() as u16,
                        handler.cell_height() as u16
                    );
                    handler.queue_response(r.as_bytes());
                },
                18 => {
                    let r = format!("\x1b[8;{};{}t", handler.grid.rows, handler.grid.cols);
                    handler.queue_response(r.as_bytes());
                },
                22 if !params.is_empty() => {
                    if params[0] == 0 {
                        handler
                            .window
                            .title_stack
                            .push(handler.window.title.clone());
                    } else if params[0] == 1 {
                        handler
                            .window
                            .title_stack
                            .push(handler.window.icon_name.clone());
                    }
                },
                23 if !params.is_empty() => {
                    if params[0] == 0 {
                        if let Some(t) = handler.window.title_stack.pop() {
                            handler.window.title = t;
                        }
                    } else if params[0] == 1
                        && let Some(t) = handler.window.title_stack.pop()
                    {
                        handler.window.icon_name = t;
                    }
                },
                1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 15 | 19 | 20 | 21 | 24 => {
                    handler.window.manipulation_pending = Some((cmd, params[1..].to_vec()));
                },
                _ => {},
            }
        },
        '}' if !intermediates.is_empty() && intermediates[0] == b'$' => {
            let _ps = param_or(params, 0, 0);
        },
        _ => {},
    }
}

pub fn modify_other_keys(handler: &mut TermHandler, params: &[u16]) {
    if params.is_empty() {
        return;
    }
    match params[0] {
        0 => handler.keyboard.modify_other_keys = zepix_vte::ModifyOtherKeys::Off,
        1 => handler.keyboard.modify_other_keys = zepix_vte::ModifyOtherKeys::CursorKeys,
        2 => handler.keyboard.modify_other_keys = zepix_vte::ModifyOtherKeys::FunctionKeys,
        4 => {
            let sub = if params.len() > 1 { params[1] } else { 0 };
            handler.keyboard.modify_other_keys = match sub {
                0 => zepix_vte::ModifyOtherKeys::Off,
                2 => zepix_vte::ModifyOtherKeys::OtherKeysNumeric,
                _ => zepix_vte::ModifyOtherKeys::OtherKeysAll,
            };
        },
        _ => {},
    }
}

pub fn base64_decode(input: &str) -> String {
    const TABLE: [i8; 256] = {
        let mut t = [-1i8; 256];
        let chars = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut i = 0;
        while i < chars.len() {
            t[chars[i] as usize] = i as i8;
            i += 1;
        }
        t[b'=' as usize] = 0;
        t
    };
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    let mut i = 0;
    while i < bytes.len() {
        let a = TABLE
            .get(bytes.get(i).copied().unwrap_or(0) as usize)
            .copied()
            .unwrap_or(-1);
        let b = TABLE
            .get(bytes.get(i + 1).copied().unwrap_or(0) as usize)
            .copied()
            .unwrap_or(-1);
        if a < 0 || b < 0 {
            break;
        }
        out.push(((a as u32) << 2 | (b as u32) >> 4) as u8);
        let c = TABLE
            .get(bytes.get(i + 2).copied().unwrap_or(0) as usize)
            .copied()
            .unwrap_or(-1);
        if c >= 0 {
            out.push(((b as u32) << 4 | (c as u32) >> 2) as u8);
            let d = TABLE
                .get(bytes.get(i + 3).copied().unwrap_or(0) as usize)
                .copied()
                .unwrap_or(-1);
            if d >= 0 {
                out.push(((c as u32) << 6 | d as u32) as u8);
            }
        }
        i += 4;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn param_or(params: &[u16], i: usize, default: u16) -> u16 {
    params.get(i).copied().filter(|&p| p > 0).unwrap_or(default)
}
