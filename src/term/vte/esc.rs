use crate::term::{
    charset::GlMap,
    scrollback::{LINE_DHL_BOTTOM, LINE_DHL_TOP, LINE_DWL},
    vte::{
        handler::TermHandler,
        reset, response,
        types::{MODE_APP_KEYPAD, MODE_PROTECT, SavedState},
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
                        handler.grid.set_line_type(LINE_DWL);
                    },
                    '4' => {
                        handler.grid.set_line_type(LINE_DHL_TOP);
                    },
                    '5' => {
                        handler.grid.set_line_type(LINE_DHL_BOTTOM);
                    },
                    '6' => {
                        handler.grid.set_line_type(LINE_DHL_TOP);
                    },
                    '8' => {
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
            handler.saved.push(SavedState {
                col: handler.grid.cursor.col,
                row,
                sgr: handler.sgr.clone(),
            });
            handler.grid.save_cursor();
        },
        '8' => {
            if let Some(s) = handler.saved.pop() {
                handler.sgr = s.sgr;
                handler.grid.cursor.col = s.col;
                handler.grid.cursor.row = if handler.grid.is_alt {
                    s.row
                } else {
                    let sb_len = handler
                        .grid
                        .state
                        .scrollback
                        .len()
                        .max(handler.grid.cursor.row + 1);
                    let viewport_top = sb_len.saturating_sub(handler.grid.rows());
                    viewport_top + s.row
                };
            }
            handler.grid.restore_cursor();
        },
        '=' => handler.modes |= MODE_APP_KEYPAD,
        '>' => handler.modes &= !MODE_APP_KEYPAD,
        'D' => {
            let sb_len = handler.grid.scrollback().len();
            let region_bottom = if handler.grid.is_alt {
                handler.grid.alt.state.scroll_region_bottom
            } else {
                let vs = sb_len.saturating_sub(handler.grid.rows());
                (vs + handler
                    .grid
                    .scroll_region_bottom
                    .min(handler.grid.rows().saturating_sub(1)))
                .min(sb_len.saturating_sub(1))
            };
            if handler.grid.cursor.row >= region_bottom {
                handler.grid.scroll_up(1);
            } else {
                handler.grid.cursor.row += 1;
            }
        },
        'E' => {
            handler.grid.newline();
            handler.grid.carriage_return();
        },
        'H' => handler.grid.tab_set(),
        'M' => {
            if handler.grid.cursor.row > handler.grid.scroll_region_top {
                handler.grid.cursor.row -= 1;
            } else {
                handler.grid.scroll_down(1);
            }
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
