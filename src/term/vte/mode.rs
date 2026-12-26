use crate::term::vte::{handler::TermHandler, types::*};

fn mode_bit(mode: u16) -> Option<u64> {
    for &(m, bit) in MODE_BIT_TABLE {
        if m == mode {
            return Some(bit);
        }
    }
    None
}

fn set_bit(handler: &mut TermHandler, bit: u64, state: bool) {
    if state {
        handler.modes |= bit;
    } else {
        handler.modes &= !bit;
    }
}

pub fn get_state(handler: &TermHandler, mode: u16) -> bool {
    if let Some(bit) = mode_bit(mode) {
        return handler.modes & bit != 0;
    }

    match mode {
        9 => handler.mouse.tracking_mode == 1,
        47 | 1047 | 1049 => handler.grid.is_alt,
        1000 => handler.mouse.tracking_mode == 2,
        1002 => handler.mouse.tracking_mode == 3,
        1003 => handler.mouse.tracking_mode == 4,
        1005 => handler.mouse.encoding == 1,
        1006 => handler.mouse.encoding == 2,
        1015 => handler.mouse.encoding == 3,
        1007 | 1035 => false,
        _ => false,
    }
}

pub fn set(handler: &mut TermHandler, mode: u16, state: bool) {
    if let Some(bit) = mode_bit(mode) {
        set_bit(handler, bit, state);
        handle_special_mode(handler, mode, state);
        return;
    }

    match mode {
        1 => {
            if state {
                handler.modes |= crate::term::vte::types::MODE_APP_CURSOR;
            } else {
                handler.modes &= !crate::term::vte::types::MODE_APP_CURSOR;
            }
        },
        2 => {},
        3 => {},
        9 => {
            if state {
                handler.mouse.tracking_mode = 1;
            } else if handler.mouse.tracking_mode == 1 {
                handler.mouse.tracking_mode = 0;
            }
        },
        40 => {},
        47 | 1047 => {
            if state {
                handler.saved_alt.clear();
                handler.grid.enter_alt();
            } else {
                handler.grid.exit_alt();
                // Reset mouse reporting when leaving the alternate screen so a
                // TUI/pager that exits without explicit `?1000l`/`?1006l` cannot
                // leak SGR mouse sequences into the shell prompt.
                handler.mouse.tracking_mode = 0;
                handler.mouse.encoding = 0;
                set_bit(handler, MODE_SGR_PIXELS, false);
            }
        },
        1049 => {
            if state {
                crate::term::vte::esc::save_cursor_state(handler);
                handler.saved_alt.clear();
                handler.grid.enter_alt();
            } else {
                handler.grid.exit_alt();
                crate::term::vte::esc::restore_cursor_state(handler);
                handler.mouse.tracking_mode = 0;
                handler.mouse.encoding = 0;
                set_bit(handler, MODE_SGR_PIXELS, false);
            }
        },
        1048 => {
            if state {
                crate::term::vte::esc::save_cursor_state(handler);
            } else {
                crate::term::vte::esc::restore_cursor_state(handler);
            }
        },
        1000 => {
            if state {
                handler.mouse.tracking_mode = 2;
            } else if handler.mouse.tracking_mode == 2 {
                handler.mouse.tracking_mode = 0;
            }
        },
        1002 => {
            if state {
                handler.mouse.tracking_mode = 3;
            } else if handler.mouse.tracking_mode == 3 {
                handler.mouse.tracking_mode = 0;
            }
        },
        1003 => {
            if state {
                handler.mouse.tracking_mode = 4;
            } else if handler.mouse.tracking_mode == 4 {
                handler.mouse.tracking_mode = 0;
                set_bit(handler, MODE_SGR_PIXELS, false);
            }
        },
        1005 => {
            if state {
                handler.mouse.encoding = 1;
                set_bit(handler, MODE_SGR_PIXELS, false);
            } else if handler.mouse.encoding == 1 {
                handler.mouse.encoding = 0;
            }
        },
        1006 => {
            if state {
                handler.mouse.encoding = 2;
                set_bit(handler, MODE_SGR_PIXELS, false);
            } else if handler.mouse.encoding == 2 {
                handler.mouse.encoding = 0;
            }
        },
        1007 => {},
        1015 => {
            if state {
                handler.mouse.encoding = 3;
                set_bit(handler, MODE_SGR_PIXELS, false);
            } else if handler.mouse.encoding == 3 {
                handler.mouse.encoding = 0;
            }
        },
        1035 => {},
        _ => {},
    }
}

fn handle_special_mode(handler: &mut TermHandler, mode: u16, state: bool) {
    match mode {
        6 => {
            // DECOM: setting or resetting origin mode homes the cursor.
            if state {
                handler.grid.move_cursor_row(handler.grid.scroll_region_top);
            } else {
                handler.grid.move_cursor_row(0);
            }
            handler.grid.move_cursor_col(0);
        },
        12 => {
            // ATT610 cursor blink control.
            handler.cursor.blink = Some(state);
        },
        25 => {
            // DECTCEM: show/hide cursor. The renderer reads
            // `TermHandler::cursor.visible` when publishing cursor state.
            handler.cursor.visible = state;
        },
        7 => {
            handler.grid.auto_wrap = state;
            handler.grid.alt.state.auto_wrap = state;
            if !state {
                handler.grid.clear_pending_wrap();
            }
        },
        69 => {
            handler.grid.use_margins = state;
            if handler.grid.is_alt {
                handler.grid.alt.state.use_margins = state;
            }
        },
        1016 => {
            if state {
                handler.mouse.encoding = 2;
            } else if handler.mouse.encoding == 2 {
                handler.mouse.encoding = 0;
            }
        },
        2026 => {
            let was_sync = handler.grid.sync_output;
            handler.grid.sync_output = state;
            handler.grid.sync_output_since = if state {
                Some(
                    handler
                        .grid
                        .sync_output_since
                        .unwrap_or_else(std::time::Instant::now),
                )
            } else {
                None
            };
            if !state && was_sync {
                handler.grid.sync_completed_gen = handler.grid.sync_completed_gen.wrapping_add(1);
                handler.grid.state.scrollback.sync_completed_gen.store(
                    handler.grid.sync_completed_gen,
                    std::sync::atomic::Ordering::Release,
                );
            }
            handler
                .grid
                .state
                .scrollback
                .sync_output
                .store(state, std::sync::atomic::Ordering::Release);
        },
        _ => {},
    }
}
