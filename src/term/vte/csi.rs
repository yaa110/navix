use navix_vte::CursorShape;

use crate::term::vte::{handler::TermHandler, mode, print, response, sgr, types::SavedState};

pub fn dispatch(h: &mut TermHandler, params: &[u16], intermediates: &[u8], final_byte: char) {
    match final_byte {
        'm' => {
            if !intermediates.is_empty() {
                if intermediates[0] == b'>' {
                    modify_other_keys(h, params);
                } else if intermediates[0] == b'?' {
                    if params.first() == Some(&4) {
                        let level = match h.modify_other_keys {
                            navix_vte::ModifyOtherKeys::Off => 0u16,
                            navix_vte::ModifyOtherKeys::CursorKeys => 1,
                            navix_vte::ModifyOtherKeys::FunctionKeys => 2,
                            navix_vte::ModifyOtherKeys::OtherKeysAll => 4,
                            navix_vte::ModifyOtherKeys::OtherKeysNumeric => 4,
                        };
                        let sub = if matches!(
                            h.modify_other_keys,
                            navix_vte::ModifyOtherKeys::OtherKeysNumeric
                        ) {
                            2
                        } else {
                            0
                        };
                        let response = format!("\x1b[?4;{};{}m", level, sub);
                        h.queue_response(response.as_bytes());
                    }
                }
            } else {
                sgr::apply(h, params);
            }
        },
        'A' => h.grid.move_cursor_up(param_or(params, 0, 1) as usize),
        'B' => h.grid.move_cursor_down(param_or(params, 0, 1) as usize),
        'C' => h.grid.move_cursor_forward(param_or(params, 0, 1) as usize),
        'D' => h.grid.move_cursor_backward(param_or(params, 0, 1) as usize),
        'E' => {
            h.grid.move_cursor_down(param_or(params, 0, 1) as usize);
            h.grid.carriage_return();
        },
        'F' => {
            h.grid.move_cursor_up(param_or(params, 0, 1) as usize);
            h.grid.carriage_return();
        },
        'G' => {
            let col = param_or(params, 0, 1).saturating_sub(1);
            h.grid.move_cursor_col(col as usize);
        },
        'H' | 'f' => {
            let row = param_or(params, 0, 1).saturating_sub(1);
            let col = param_or(params, 1, 1).saturating_sub(1);
            if h.origin_mode {
                h.grid
                    .move_cursor_row(h.grid.scroll_region_top + row as usize);
            } else {
                h.grid.move_cursor_row(row as usize);
            }
            h.grid.move_cursor_col(col as usize);
        },
        'J' => {
            if !intermediates.is_empty() && intermediates[0] == b'?' {
                h.protect_mode = true;
            }
            h.grid.erase_display(param_or(params, 0, 0));
            if h.protect_mode {
                h.protect_mode = false;
            }
        },
        'K' => {
            if !intermediates.is_empty() && intermediates[0] == b'?' {
                h.protect_mode = true;
            }
            h.grid.erase_line(param_or(params, 0, 0));
            if h.protect_mode {
                h.protect_mode = false;
            }
        },
        'L' => h.grid.insert_lines(param_or(params, 0, 1) as usize),
        'M' => h.grid.delete_lines(param_or(params, 0, 1) as usize),
        'P' => h.grid.delete_chars(param_or(params, 0, 1) as usize),
        '@' => h.grid.insert_chars(param_or(params, 0, 1) as usize),
        'X' => h.grid.erase_chars(param_or(params, 0, 1) as usize),
        'W' => {
            let m = param_or(params, 0, 0);
            match m {
                0 => h.grid.tab_set(),
                2 => h.grid.tab_clear(0),
                5 => h.grid.tab_clear(3),
                _ => {},
            }
        },
        'S' => h.grid.scroll_up(param_or(params, 0, 1) as usize),
        'T' => {
            if params.is_empty() || params[0] == 0 {
                h.grid.scroll_down(1);
            } else {
                h.grid.scroll_down(params[0] as usize);
            }
        },
        'b' => {
            let n = param_or(params, 0, 1).max(1) as usize;
            let ch = h.last_char;
            for _ in 0..n {
                print::dispatch_print(h, ch);
            }
        },
        'd' => {
            let row = param_or(params, 0, 1).saturating_sub(1);
            h.grid.move_cursor_row(row as usize);
        },
        'e' => h.grid.move_cursor_down(param_or(params, 0, 1) as usize),
        'a' => h.grid.move_cursor_forward(param_or(params, 0, 1) as usize),
        'Z' => {
            let n = param_or(params, 0, 1).max(1) as usize;
            for _ in 0..n {
                h.grid.tab_prev();
            }
        },
        'I' => {
            let n = param_or(params, 0, 1).max(1) as usize;
            for _ in 0..n {
                h.grid.tab_next();
            }
        },
        'g' => h.grid.tab_clear(param_or(params, 0, 0)),
        'h' => {
            for &p in params {
                if intermediates.is_empty() || intermediates[0] == b'?' {
                    mode::set(h, p, true);
                } else if p == 1 {
                    h.application_cursor = true;
                }
            }
        },
        'l' => {
            for &p in params {
                if intermediates.is_empty() || intermediates[0] == b'?' {
                    mode::set(h, p, false);
                } else if p == 1 {
                    h.application_cursor = false;
                }
            }
        },
        'n' => {
            if !intermediates.is_empty() {
                if intermediates[0] == b'>' {
                    for &p in params {
                        if p == 6 {
                            let r = format!("\x1b[>{};{}n", h.grid.rows, h.grid.cols);
                            h.queue_response(r.as_bytes());
                        }
                    }
                    return;
                }
                if intermediates[0] == b'?' {
                    for &p in params {
                        match p {
                            6 => {
                                let row = h.grid.cursor_row + 1;
                                let col = h.grid.cursor_col + 1;
                                let r = format!("\x1b[?{};{};1n", row, col);
                                h.queue_response(r.as_bytes());
                            },
                            996 | 997 => response::respond_color_scheme(h),
                            _ => {},
                        }
                    }
                    return;
                }
            }
            match param_or(params, 0, 0) {
                5 => response::respond_dsr(h, 5),
                6 => response::respond_dsr(h, 6),
                _ => {},
            }
        },
        'c' => {
            if !intermediates.is_empty() {
                if intermediates[0] == b'>' {
                    response::respond_da2(h);
                } else if intermediates[0] == b'=' {
                    response::respond_da3(h);
                }
            } else if param_or(params, 0, 0) == 0 {
                response::respond_da(h, true);
            }
        },
        'q' => {
            if !intermediates.is_empty() {
                match intermediates[0] {
                    b' ' => {
                        h.cursor_shape = match param_or(params, 0, 0) {
                            0 | 1 => CursorShape::BlinkingBlock,
                            2 => CursorShape::SteadyBlock,
                            3 => CursorShape::BlinkingUnderline,
                            4 => CursorShape::SteadyUnderline,
                            5 => CursorShape::BlinkingBar,
                            6 => CursorShape::SteadyBar,
                            _ => CursorShape::Default,
                        };
                    },
                    b'>' => response::respond_xtversion(h),
                    b'"' => {
                        h.protect_mode = param_or(params, 0, 0) > 0;
                    },
                    _ => {},
                }
            }
        },
        'p' => {
            if !intermediates.is_empty() {
                match intermediates[0] {
                    b'$' => {
                        for &mode in params {
                            response::respond_decrqm(h, mode);
                        }
                    },
                    b'"' => {
                        h.decsace_extent = param_or(params, 0, 0) == 1;
                    },
                    _ => {},
                }
            }
        },
        'r' => {
            if !intermediates.is_empty() {
                match intermediates[0] {
                    b'$' => {
                        let _top = param_or(params, 0, 1).saturating_sub(1) as usize;
                        let _left = param_or(params, 1, 1).saturating_sub(1) as usize;
                        let _bottom = param_or(params, 2, h.grid.active_rows() as u16)
                            .saturating_sub(1) as usize;
                        let _right =
                            param_or(params, 3, h.grid.cols as u16).saturating_sub(1) as usize;
                    },
                    _ => {
                        for &mode in params {
                            if let Some(idx) = h.saved_modes.iter().position(|m| m.mode == mode) {
                                h.saved_modes.remove(idx);
                            }
                            mode::set(h, mode, false);
                        }
                    },
                }
            } else {
                let top = param_or(params, 0, 1).saturating_sub(1);
                let bottom = param_or(params, 1, h.grid.active_rows() as u16).saturating_sub(1);
                h.grid.set_scroll_region(top as usize, bottom as usize);
                h.grid.move_cursor_col(0);
                h.grid.move_cursor_row(0);
            }
        },
        's' => {
            if !intermediates.is_empty() {
                match intermediates[0] {
                    b'?' => {
                        for &mode in params {
                            h.saved_modes.push(crate::term::vte::types::SavedMode {
                                mode,
                                state: mode::get_state(h, mode),
                            });
                            mode::set(h, mode, false);
                        }
                    },
                    b'>' => {
                        h.mouse_encoding = if param_or(params, 0, 0) >= 1 { 1 } else { 0 };
                    },
                    _ => {},
                }
            } else {
                if h.left_right_margin_mode {
                    let left = param_or(params, 0, 1).saturating_sub(1) as usize;
                    let right = param_or(params, 1, h.grid.cols as u16).saturating_sub(1) as usize;
                    h.grid.set_margins(left, right);
                }
                h.saved.push(SavedState {
                    col: h.grid.cursor_col,
                    row: h.grid.cursor_row,
                    sgr: h.sgr.clone(),
                });
                h.grid.save_cursor();
            }
        },
        'u' => {
            if !intermediates.is_empty() {
                match intermediates[0] {
                    b'>' => {
                        h.kitty_keyboard.push_flags();
                    },
                    b'<' => {
                        h.kitty_keyboard.pop_flags();
                    },
                    b'?' => {
                        let bits = h.kitty_keyboard.flags.to_bits();
                        let r = format!("\x1b[?{}u", bits);
                        h.queue_response(r.as_bytes());
                    },
                    _ => {},
                }
            } else if !params.is_empty() && params[0] == 1 {
                let op = param_or(params, 1, 1);
                h.kitty_keyboard
                    .set_flags(op as u8, param_or(params, 2, 0) as u8);
            } else {
                if let Some(s) = h.saved.pop() {
                    h.sgr = s.sgr;
                    h.grid.cursor_col = s.col;
                    h.grid.cursor_row = s.row;
                }
                h.grid.restore_cursor();
            }
        },
        't' => {
            let cmd = param_or(params, 0, 0);
            match cmd {
                14 => {
                    let r = format!("\x1b[4;{};{}t", h.grid.rows, h.grid.cell_height as u16);
                    h.queue_response(r.as_bytes());
                },
                16 => {
                    let r = format!(
                        "\x1b[6;{};{}t",
                        h.cell_width() as u16,
                        h.cell_height() as u16
                    );
                    h.queue_response(r.as_bytes());
                },
                18 => {
                    let r = format!("\x1b[8;{};{}t", h.grid.rows, h.grid.cols);
                    h.queue_response(r.as_bytes());
                },
                22 => {
                    if !params.is_empty() {
                        if params[0] == 0 {
                            h.title_stack.push(h.window_title.clone());
                        } else if params[0] == 1 {
                            h.title_stack.push(h.icon_name.clone());
                        }
                    }
                },
                23 => {
                    if !params.is_empty() {
                        if params[0] == 0 {
                            if let Some(t) = h.title_stack.pop() {
                                h.window_title = t;
                            }
                        } else if params[0] == 1 {
                            if let Some(t) = h.title_stack.pop() {
                                h.icon_name = t;
                            }
                        }
                    }
                },
                _ => {},
            }
            h.window_manip_pending = Some((cmd, params[1..].to_vec()));
        },
        '}' => {
            if !intermediates.is_empty() && intermediates[0] == b'$' {
                let _ps = param_or(params, 0, 0);
            }
        },
        _ => {},
    }
}

pub fn modify_other_keys(h: &mut TermHandler, params: &[u16]) {
    if params.is_empty() {
        return;
    }
    match params[0] {
        0 => h.modify_other_keys = navix_vte::ModifyOtherKeys::Off,
        1 => h.modify_other_keys = navix_vte::ModifyOtherKeys::CursorKeys,
        2 => h.modify_other_keys = navix_vte::ModifyOtherKeys::FunctionKeys,
        4 => {
            let sub = if params.len() > 1 { params[1] } else { 0 };
            h.modify_other_keys = match sub {
                0 => navix_vte::ModifyOtherKeys::Off,
                2 => navix_vte::ModifyOtherKeys::OtherKeysNumeric,
                _ => navix_vte::ModifyOtherKeys::OtherKeysAll,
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

#[inline]
pub fn param_or(params: &[u16], i: usize, default: u16) -> u16 {
    params.get(i).copied().filter(|&p| p > 0).unwrap_or(default)
}
