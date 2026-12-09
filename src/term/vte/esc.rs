use crate::term::{
    charset::GlMap,
    scrollback::{LINE_DHL_BOTTOM, LINE_DHL_TOP, LINE_DWL, LINE_NORMAL},
    vte::{
        handler::TermHandler,
        reset, response,
        types::{MODE_APP_KEYPAD, MODE_AUTO_WRAP, MODE_ORIGIN, MODE_PROTECT, SavedState},
    },
};

pub fn dispatch(handler: &mut TermHandler, intermediates: &[u8], ignore: bool, final_byte: char) {
    if ignore {
        return;
    }
    if !intermediates.is_empty() {
        match intermediates[0] {
            b'(' | b')' | b'*' | b'+' => {
                let g = match intermediates[0] {
                    b'(' => GlMap::G0,
                    b')' => GlMap::G1,
                    b'*' => GlMap::G2,
                    b'+' => GlMap::G3,
                    _ => return,
                };
                handler.charset.designator(g, final_byte);
                return;
            },
            b'#' => {
                match final_byte {
                    '3' => {
                        handler.grid.set_line_type(LINE_DHL_TOP);
                    },
                    '4' => {
                        handler.grid.set_line_type(LINE_DHL_BOTTOM);
                    },
                    '5' => {
                        handler.grid.set_line_type(LINE_NORMAL);
                    },
                    '6' => {
                        handler.grid.set_line_type(LINE_DWL);
                    },
                    '8' => {
                        handler.modes &= !MODE_ORIGIN;
                        handler.grid.alignment_test();
                    },
                    _ => {},
                }
                return;
            },
            _ => {},
        }
    }
    match final_byte {
        '7' => {
            let row = if handler.grid.is_alt {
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
            handler.saved.clear();
            handler.saved.push(SavedState {
                col: handler.grid.cursor.col,
                row,
                sgr: handler.sgr.clone(),
                charset: handler.charset.clone(),
                origin_mode: handler.modes & MODE_ORIGIN != 0,
                auto_wrap: handler.grid.auto_wrap,
                pending_wrap: handler.grid.cursor.pending_wrap,
            });
            handler.grid.save_cursor();
        },
        '8' => {
            if let Some(s) = handler.saved.last().cloned() {
                handler.sgr = s.sgr;
                handler.charset = s.charset;
                if s.origin_mode {
                    handler.modes |= MODE_ORIGIN;
                } else {
                    handler.modes &= !MODE_ORIGIN;
                }
                handler.grid.auto_wrap = s.auto_wrap;
                handler.grid.alt.state.auto_wrap = s.auto_wrap;
                if s.auto_wrap {
                    handler.modes |= MODE_AUTO_WRAP;
                } else {
                    handler.modes &= !MODE_AUTO_WRAP;
                }
                handler.grid.set_erase_bg(handler.sgr.bg);
                let col = s.col.min(handler.grid.cols().saturating_sub(1));
                handler.grid.cursor.col = col;
                handler.grid.cursor.pending_wrap = s.pending_wrap;
                if handler.grid.is_alt {
                    let row = s.row.min(handler.grid.alt.rows.saturating_sub(1));
                    handler.grid.cursor.row = row;
                    handler.grid.alt.state.cursor_col = col;
                    handler.grid.alt.state.cursor_row = row;
                    handler.grid.alt.state.pending_wrap = s.pending_wrap;
                } else {
                    let sb_len = handler
                        .grid
                        .state
                        .scrollback
                        .len()
                        .max(handler.grid.cursor.row + 1);
                    let viewport_top = sb_len.saturating_sub(handler.grid.rows());
                    let clamped = s.row.min(handler.grid.rows().saturating_sub(1));
                    handler.grid.cursor.row = viewport_top + clamped;
                    handler.grid.ensure_row();
                }
            } else {
                handler.grid.restore_cursor();
            }
        },
        '=' => handler.modes |= MODE_APP_KEYPAD,
        '>' => handler.modes &= !MODE_APP_KEYPAD,
        'D' => {
            // IND (Index): identical to LF — scrolls only when cursor == region_bottom.
            handler.grid.newline();
        },
        'E' => {
            handler.grid.newline();
            handler.grid.carriage_return();
        },
        'H' => handler.grid.tab_set(),
        'M' => {
            reverse_index(handler);
        },
        'N' => handler.charset.single_shift(GlMap::G2),
        'O' => handler.charset.single_shift(GlMap::G3),
        'V' => handler.modes |= MODE_PROTECT,
        'W' => handler.modes &= !MODE_PROTECT,
        'Z' => response::respond_da(handler, false),
        'c' => reset::hard(handler),
        'n' => handler.charset.lock_shift(GlMap::G2),
        'o' => handler.charset.lock_shift(GlMap::G3),
        '~' => handler.charset.lock_shift_gr(GlMap::G1),
        '}' => handler.charset.lock_shift_gr(GlMap::G2),
        '|' => handler.charset.lock_shift_gr(GlMap::G3),
        '6' => {
            // DECBI - Back Index: move cursor left, scroll if at left margin
            if handler.grid.cursor.col > handler.grid.margin_left {
                handler.grid.cursor.col -= 1;
            } else if handler.grid.is_alt {
                handler.grid.alt.state.cursor_col = handler.grid.alt.cols.saturating_sub(1);
            }
        },
        '9' => {
            // DECFI - Forward Index: move cursor right, scroll if at right margin
            let right = if handler.grid.is_alt {
                handler.grid.alt.cols.saturating_sub(1)
            } else if handler.grid.use_margins {
                handler.grid.margin_right
            } else {
                handler.grid.cols().saturating_sub(1)
            };
            if handler.grid.cursor.col < right {
                handler.grid.cursor.col += 1;
            } else if handler.grid.is_alt {
                handler.grid.alt.state.cursor_col = 0;
            }
        },
        _ => {},
    }
}

/// Reverse Index (RI): move cursor up one line, or scroll the scroll region
/// down by 1 ONLY when cursor is exactly at the top of the active scroll region.
pub fn reverse_index(handler: &mut TermHandler) {
    handler.grid.clear_pending_wrap();
    if handler.grid.is_alt {
        let top = handler.grid.alt.state.scroll_region_top;
        if handler.grid.alt.state.cursor_row == top {
            handler.grid.scroll_down(1);
        } else if handler.grid.alt.state.cursor_row > 0 {
            handler.grid.alt.state.cursor_row -= 1;
            handler.grid.cursor.row = handler.grid.alt.state.cursor_row;
        }
    } else {
        let sb_len = handler
            .grid
            .state
            .scrollback
            .len()
            .max(handler.grid.cursor.row + 1);
        let viewport_top = sb_len.saturating_sub(handler.grid.rows());
        let region_top = viewport_top + handler.grid.scroll_region_top;
        if handler.grid.cursor.row == region_top {
            handler.grid.scroll_down(1);
        } else if handler.grid.cursor.row > viewport_top {
            handler.grid.cursor.row -= 1;
        }
    }
}
