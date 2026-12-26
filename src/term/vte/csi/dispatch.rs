use crate::term::vte::{
    csi::{self, params::CsiParams},
    handler::TermHandler,
    types::{MODE_DECSACE_EXTENT, MODE_PROTECT, SavedMode},
};

fn param_or(params: &[u16], i: usize, default: u16) -> u16 {
    params.get(i).copied().filter(|&p| p > 0).unwrap_or(default)
}

pub fn dispatch(
    handler: &mut TermHandler,
    params: &[u16],
    subparams: u32,
    intermediates: &[u8],
    ignore: bool,
    final_byte: char,
) {
    if ignore {
        return;
    }
    let p = CsiParams::new(params, subparams, intermediates, final_byte);

    match final_byte {
        'm' => dispatch_m(handler, params, &p),
        'A' if intermediates.is_empty() => csi::cursor::cursor_up(handler, &p),
        'B' if intermediates.is_empty() => csi::cursor::cursor_down(handler, &p),
        'C' if intermediates.is_empty() => csi::cursor::cursor_forward(handler, &p),
        'D' if intermediates.is_empty() => csi::cursor::cursor_backward(handler, &p),
        'E' if intermediates.is_empty() => csi::cursor::cursor_next_line(handler, &p),
        'F' if intermediates.is_empty() => csi::cursor::cursor_prev_line(handler, &p),
        'G' | '`' if intermediates.is_empty() => {
            csi::cursor::cursor_horizontal_absolute(handler, &p)
        },
        'H' | 'f' if intermediates.is_empty() => csi::cursor::cursor_position(handler, &p),
        'J' if intermediates.is_empty() || intermediates == b"?" => {
            csi::erase::erase_display(handler, &p)
        },
        'K' if intermediates.is_empty() || intermediates == b"?" => {
            csi::erase::erase_line(handler, &p)
        },
        'L' if intermediates.is_empty() => csi::erase::insert_lines(handler, &p),
        'M' if intermediates.is_empty() => csi::erase::delete_lines(handler, &p),
        'P' if intermediates.is_empty() => csi::erase::delete_chars(handler, &p),
        '@' if intermediates.is_empty() => csi::erase::insert_chars(handler, &p),
        'X' if intermediates.is_empty() => csi::erase::erase_chars(handler, &p),
        'W' => dispatch_w(handler, &p),
        'S' if intermediates.is_empty() => handler.grid.scroll_up(param_or(params, 0, 1) as usize),
        'T' => dispatch_t(handler, params, intermediates),
        'b' if intermediates.is_empty() => dispatch_b(handler, params),
        'd' if intermediates.is_empty() => csi::cursor::cursor_vertical_absolute(handler, &p),
        'e' if intermediates.is_empty() => csi::cursor::cursor_down(handler, &p),
        'a' if intermediates.is_empty() => csi::cursor::cursor_forward(handler, &p),
        'j' if intermediates.is_empty() => csi::cursor::cursor_backward(handler, &p),
        'k' if intermediates.is_empty() => csi::cursor::cursor_up(handler, &p),
        'Z' if intermediates.is_empty() => csi::cursor::cursor_backward_tab(handler, &p),
        'I' if intermediates.is_empty() => csi::cursor::cursor_forward_tab(handler, &p),
        'g' if intermediates.is_empty() => handler.grid.tab_clear(param_or(params, 0, 0)),
        'h' => csi::mode::set_mode(handler, &p),
        'l' => csi::mode::reset_mode(handler, &p),
        'n' => dispatch_n(handler, params, intermediates, &p),
        'c' => dispatch_c(handler, params, &p),
        'q' => dispatch_q(handler, params, &p),
        'p' => dispatch_p(handler, params, intermediates, &p),
        'x' if p.intermediates.first() == Some(&b'$') => dispatch_rect_fill(handler, params, &p),
        'z' if p.intermediates.first() == Some(&b'$') => {
            dispatch_rect_fill_space(handler, params);
        },
        '{' if p.intermediates.first() == Some(&b'$') => {
            dispatch_rect_fill_space(handler, params);
        },
        'v' if p.intermediates.first() == Some(&b'$') => {
            dispatch_rect_copy(handler, params, &p);
        },
        'r' => dispatch_r(handler, params, intermediates, &p),
        's' => dispatch_s(handler, params, &p),
        'u' => dispatch_u(handler, params, &p),
        't' if intermediates.is_empty() => csi::window::window_manipulation(handler, &p),
        '}' => {},
        _ => {},
    }
}

fn dispatch_m(handler: &mut TermHandler, params: &[u16], p: &CsiParams<'_>) {
    if p.has_intermediate(b'>') {
        csi::keyboard::modify_other_keys(handler, params);
    } else if p.has_intermediate(b'?') && params.first() == Some(&4) {
        let level = match handler.keyboard.modify_other_keys {
            navix_vte::ModifyOtherKeys::Off => 0u16,
            navix_vte::ModifyOtherKeys::CursorKeys => 1,
            navix_vte::ModifyOtherKeys::FunctionKeys => 2,
            navix_vte::ModifyOtherKeys::OtherKeysAll => 4,
            navix_vte::ModifyOtherKeys::OtherKeysNumeric => 4,
        };
        let sub = if matches!(
            handler.keyboard.modify_other_keys,
            navix_vte::ModifyOtherKeys::OtherKeysNumeric
        ) {
            2
        } else {
            0
        };
        handler.queue_response(format!("\x1b[?4;{};{}m", level, sub).as_bytes());
    } else if p.intermediates.is_empty() {
        csi::sgr::select_graphic_rendition(handler, p);
    }
}

fn dispatch_w(handler: &mut TermHandler, p: &CsiParams<'_>) {
    if p.intermediates == b"?" {
        // DECST8C (`CSI ? 5 W`): reset tab stops to every 8 columns.
        if p.get(0, 0) == 5 {
            handler.grid.tab_reset_8();
        }
        return;
    }
    if !p.intermediates.is_empty() {
        return;
    }
    match p.get(0, 0) {
        0 => handler.grid.tab_set(),
        2 => handler.grid.tab_clear(0),
        5 => handler.grid.tab_clear(3),
        _ => {},
    }
}

fn dispatch_t(handler: &mut TermHandler, params: &[u16], intermediates: &[u8]) {
    // SD (Scroll Down) is `CSI Ps T` with no intermediates and at most 1 param.
    // Multi-param `CSI Ps;Ps;Ps;Ps;Ps T` (XTerm mouse highlight) and `CSI > ... T`
    // (title mode reset) must not scroll the screen.
    if !intermediates.is_empty() || params.len() > 1 {
        return;
    }
    let n = param_or(params, 0, 1) as usize;
    handler.grid.scroll_down(n);
}

fn dispatch_b(handler: &mut TermHandler, params: &[u16]) {
    use crate::term::vte::print;
    let ch = handler.last_char;
    if ch == '\0' {
        return;
    }
    let max_cells = handler
        .grid
        .cols()
        .saturating_mul(handler.grid.active_rows())
        .max(1);
    let n = (param_or(params, 0, 1) as usize).min(max_cells);
    for _ in 0..n {
        print::dispatch_print(handler, ch);
    }
}

fn dispatch_n(handler: &mut TermHandler, params: &[u16], _intermediates: &[u8], p: &CsiParams<'_>) {
    use crate::term::vte::response;
    if p.has_intermediate(b'>') {
        for &p in params {
            if p == 6 {
                let r = format!("\x1b[>{};{}n", handler.grid.rows(), handler.grid.cols());
                handler.queue_response(r.as_bytes());
            }
        }
        return;
    }
    if p.has_intermediate(b'?') {
        for &p in params {
            match p {
                6 => {
                    let row = if handler.grid.is_alt {
                        handler.grid.cursor.row + 1
                    } else {
                        let sb_len = handler
                            .grid
                            .state
                            .scrollback
                            .len()
                            .max(handler.grid.cursor.row + 1);
                        let viewport_top = sb_len.saturating_sub(handler.grid.rows());
                        handler.grid.cursor.row.saturating_sub(viewport_top) + 1
                    };
                    let r = format!("\x1b[?{};{};1R", row, handler.grid.cursor.col + 1);
                    handler.queue_response(r.as_bytes());
                },
                996 | 997 => response::respond_color_scheme(handler),
                _ => {},
            }
        }
        return;
    }
    if !p.intermediates.is_empty() {
        return;
    }
    match param_or(params, 0, 0) {
        5 => response::respond_dsr(handler, 5),
        6 => response::respond_dsr(handler, 6),
        _ => {},
    }
}

fn dispatch_c(handler: &mut TermHandler, params: &[u16], p: &CsiParams<'_>) {
    use crate::term::vte::response;
    if p.has_intermediate(b'>') {
        response::respond_da2(handler);
    } else if p.has_intermediate(b'=') {
        response::respond_da3(handler);
    } else if p.intermediates.is_empty() && param_or(params, 0, 0) == 0 {
        response::respond_da(handler, true);
    }
}

fn dispatch_q(handler: &mut TermHandler, params: &[u16], p: &CsiParams<'_>) {
    use crate::term::vte::response;
    if p.has_intermediate(b' ') {
        csi::keyboard::set_cursor_shape(handler, p);
    } else if p.has_intermediate(b'>') {
        response::respond_xtversion(handler);
    } else if p.has_intermediate(b'"') {
        if param_or(params, 0, 0) > 0 {
            handler.modes |= MODE_PROTECT;
        } else {
            handler.modes &= !MODE_PROTECT;
        }
    }
}

fn dispatch_p(handler: &mut TermHandler, params: &[u16], _intermediates: &[u8], p: &CsiParams<'_>) {
    use crate::term::vte::response;
    if p.has_intermediate(b'$') {
        let is_private = p.has_intermediate(b'?');
        for &mode in params {
            response::respond_decrqm(handler, mode, is_private);
        }
    } else if p.has_intermediate(b'"') {
        if param_or(params, 0, 0) == 1 {
            handler.modes |= MODE_DECSACE_EXTENT;
        } else {
            handler.modes &= !MODE_DECSACE_EXTENT;
        }
    } else if p.has_intermediate(b'!') {
        handler.soft_reset();
    }
}

fn dispatch_rect_fill(handler: &mut TermHandler, params: &[u16], _p: &CsiParams<'_>) {
    let ch = params.first().copied().unwrap_or(32) as u8 as char;
    let top = param_or(params, 1, 1).saturating_sub(1) as usize;
    let left = param_or(params, 2, 1).saturating_sub(1) as usize;
    let bottom = param_or(params, 3, handler.grid.active_rows() as u16).saturating_sub(1) as usize;
    let right = param_or(params, 4, handler.grid.cols() as u16).saturating_sub(1) as usize;
    handler.grid.rect_fill(ch, top, left, bottom, right);
}

fn dispatch_rect_fill_space(handler: &mut TermHandler, params: &[u16]) {
    let top = param_or(params, 0, 1).saturating_sub(1) as usize;
    let left = param_or(params, 1, 1).saturating_sub(1) as usize;
    let bottom = param_or(params, 2, handler.grid.active_rows() as u16).saturating_sub(1) as usize;
    let right = param_or(params, 3, handler.grid.cols() as u16).saturating_sub(1) as usize;
    handler.grid.rect_fill(' ', top, left, bottom, right);
}

fn dispatch_rect_copy(handler: &mut TermHandler, params: &[u16], _p: &CsiParams<'_>) {
    let src_t = param_or(params, 0, 1).saturating_sub(1) as usize;
    let src_l = param_or(params, 1, 1).saturating_sub(1) as usize;
    let src_b = param_or(params, 2, handler.grid.active_rows() as u16).saturating_sub(1) as usize;
    let src_r = param_or(params, 3, handler.grid.cols() as u16).saturating_sub(1) as usize;
    let dst_t = param_or(params, 4, 1).saturating_sub(1) as usize;
    let dst_l = param_or(params, 5, 1).saturating_sub(1) as usize;
    handler
        .grid
        .rect_copy(src_t, src_l, src_b, src_r, dst_t, dst_l);
}

fn dispatch_r(handler: &mut TermHandler, params: &[u16], intermediates: &[u8], p: &CsiParams<'_>) {
    if p.has_intermediate(b'$') {
        // DECCARA (CSI ... $ r) — rectangular attribute change; do not touch scroll margins.
    } else if !intermediates.is_empty() {
        for &mode in params {
            if let Some(idx) = handler.saved_modes.iter().rposition(|m| m.mode == mode) {
                let saved = handler.saved_modes.remove(idx);
                crate::term::vte::mode::set(handler, mode, saved.state);
            }
        }
    } else {
        let rows = handler.grid.active_rows();
        if rows == 0 {
            return;
        }
        let top = (param_or(params, 0, 1).saturating_sub(1) as usize).min(rows - 1);
        let bottom = (param_or(params, 1, rows as u16).saturating_sub(1) as usize).min(rows - 1);
        // Per VT100/XTerm/Ghostty, DECSTBM requires `top < bottom`; invalid
        // regions are ignored without altering margins or cursor position.
        if top >= bottom {
            return;
        }
        handler.grid.set_scroll_region(top, bottom);
        let origin = handler.modes & crate::term::vte::types::MODE_ORIGIN != 0;
        let home_row = if origin { top } else { 0 };
        let home_col = if origin && handler.grid.use_margins {
            handler.grid.margin_left
        } else {
            0
        };
        handler.grid.move_cursor_row(home_row);
        handler.grid.move_cursor_col(home_col);
    }
}

fn dispatch_s(handler: &mut TermHandler, params: &[u16], p: &CsiParams<'_>) {
    if p.has_intermediate(b'?') {
        for &mode in params {
            handler.saved_modes.push(SavedMode {
                mode,
                state: crate::term::vte::mode::get_state(handler, mode),
            });
        }
    } else if p.has_intermediate(b'>') {
        handler.mouse.encoding = if param_or(params, 0, 0) >= 1 { 1 } else { 0 };
    } else {
        csi::keyboard::save_cursor(handler, p);
    }
}

fn dispatch_u(handler: &mut TermHandler, params: &[u16], p: &CsiParams<'_>) {
    if p.has_intermediate(b'>') {
        // CSI > flags u: push current flags onto stack, then set new flags
        // from params[0]. Without applying params[0] the stack-push is a
        // no-op observably (clients send `>1u` expecting disambiguate to
        // turn on).
        handler.keyboard.kitty_keyboard.push_flags();
        let new_flags = param_or(params, 0, 0) as u8;
        handler.keyboard.kitty_keyboard.set_flags(1, new_flags);
    } else if p.has_intermediate(b'<') {
        let count = param_or(params, 0, 1).min(64);
        for _ in 0..count {
            handler.keyboard.kitty_keyboard.pop_flags();
        }
    } else if p.has_intermediate(b'?') {
        let bits = handler.keyboard.kitty_keyboard.flags.to_bits();
        handler.queue_response(format!("\x1b[?{}u", bits).as_bytes());
    } else if p.has_intermediate(b'=') {
        let flags = param_or(params, 0, 0);
        let mode = param_or(params, 1, 1);
        handler
            .keyboard
            .kitty_keyboard
            .set_flags(mode as u8, flags as u8);
    } else {
        csi::keyboard::restore_cursor(handler, p);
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
