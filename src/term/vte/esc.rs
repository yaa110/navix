use crate::term::vte::handler::TermHandler;
use crate::term::vte::{response, reset};
use crate::term::charset::GlMap;
use crate::term::vte::types::SavedState;

pub fn dispatch(h: &mut TermHandler, intermediates: &[u8], final_byte: char) {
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
                h.charset.designator(g, final_byte);
                return;
            }
            b'#' => {
                match final_byte {
                    '3' | '4' | '5' | '6' => {}
                    '8' => {
                        h.grid.alignment_test();
                    }
                    _ => {}
                }
                return;
            }
            _ => {}
        }
    }
    match final_byte {
        '7' => {
            h.saved.push(SavedState {
                col: h.grid.cursor_col,
                row: h.grid.cursor_row,
                sgr: h.sgr.clone(),
            });
            h.grid.save_cursor();
        }
        '8' => {
            if let Some(s) = h.saved.pop() {
                h.sgr = s.sgr;
                h.grid.cursor_col = s.col;
                h.grid.cursor_row = s.row;
            }
            h.grid.restore_cursor();
        }
        '=' => h.application_keypad = true,
        '>' => h.application_keypad = false,
        'D' => {
            let sb_len = h.grid.scrollback.len();
            let region_bottom = if h.grid.is_alt {
                h.grid.alt.scroll_region_bottom
            } else {
                let vs = sb_len.saturating_sub(h.grid.rows);
                (vs + h
                    .grid
                    .scroll_region_bottom
                    .min(h.grid.rows.saturating_sub(1)))
                .min(sb_len.saturating_sub(1))
            };
            if h.grid.cursor_row >= region_bottom {
                h.grid.scroll_up(1);
            } else {
                h.grid.cursor_row += 1;
            }
        }
        'E' => {
            h.grid.newline();
            h.grid.carriage_return();
        }
        'H' => h.grid.tab_set(),
        'M' => {
            if h.grid.cursor_row > h.grid.scroll_region_top {
                h.grid.cursor_row -= 1;
            } else {
                h.grid.scroll_down(1);
            }
        }
        'N' => h.charset.single_shift(GlMap::G2),
        'O' => h.charset.single_shift(GlMap::G3),
        'V' => h.protect_mode = true,
        'W' => h.protect_mode = false,
        'Z' => response::respond_da(h, false),
        'c' => reset::hard(h),
        'n' => h.charset.lock_shift(GlMap::G2),
        'o' => h.charset.lock_shift(GlMap::G3),
        '~' => h.charset.lock_shift_gr(GlMap::G1),
        '}' => h.charset.lock_shift_gr(GlMap::G2),
        '|' => h.charset.lock_shift_gr(GlMap::G3),
        _ => {}
    }
}
