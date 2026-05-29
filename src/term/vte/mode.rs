use crate::term::vte::handler::TermHandler;

pub fn get_state(h: &TermHandler, mode: u16) -> bool {
    match mode {
        1 => h.application_cursor,
        2 => false,
        3 => false,
        4 => h.insert_mode,
        5 => h.reverse_video,
        6 => h.origin_mode,
        7 => h.auto_wrap,
        8 => h.autorepeat,
        9 => h.mouse_tracking_mode == 1,
        12 => h.blinking_cursor,
        20 => h.newline_mode,
        25 => h.cursor_visible,
        40 => false,
        45 => h.reverse_wraparound,
        47 | 1047 | 1048 | 1049 => h.grid.is_alt,
        66 => h.application_keypad,
        67 => h.decbkm,
        69 => h.left_right_margin_mode,
        1000 => h.mouse_tracking_mode == 1,
        1002 => h.mouse_tracking_mode == 2,
        1003 => h.mouse_tracking_mode == 3,
        1004 => h.focus_tracking_mode,
        1005 => h.mouse_encoding == 1,
        1006 => h.mouse_tracking_mode == 3,
        1007 | 1035 | 1045 | 2027 => false,
        1015 => h.mouse_tracking_mode == 4,
        1016 => h.sgr_pixels_mode,
        1036 => h.alt_sends_escape,
        1039 => h.alt_sends_escape,
        2004 => h.bracketed_paste_mode,
        2026 => h.sync_output,
        2031 => h.color_scheme_report,
        2048 => h.inband_resize,
        _ => false,
    }
}

pub fn set(h: &mut TermHandler, mode: u16, state: bool) {
    match mode {
        1 => h.application_cursor = state,
        2 => {},
        3 => {},
        4 => h.insert_mode = state,
        5 => h.reverse_video = state,
        6 => h.origin_mode = state,
        7 => h.auto_wrap = state,
        8 => h.autorepeat = state,
        9 => {
            h.mouse_tracking_mode = if state { 1 } else { 0 };
        },
        12 => h.blinking_cursor = state,
        20 => h.newline_mode = state,
        25 => h.cursor_visible = state,
        40 => {},
        45 | 1045 => h.reverse_wraparound = state,
        47 | 1047 | 1048 | 1049 => {
            if state {
                h.grid.enter_alt()
            } else {
                h.grid.exit_alt()
            }
        },
        66 => h.application_keypad = state,
        67 => h.decbkm = state,
        69 => {
            h.left_right_margin_mode = state;
            h.grid.use_margins = state;
            if h.grid.is_alt {
                h.grid.alt.use_margins = state;
            }
        },
        1000 => h.mouse_tracking_mode = if state { 1 } else { 0 },
        1002 => h.mouse_tracking_mode = if state { 2 } else { 0 },
        1003 => {
            h.mouse_tracking_mode = if state { 3 } else { 0 };
            if !state {
                h.sgr_pixels_mode = false;
            }
        },
        1004 => h.focus_tracking_mode = state,
        1005 => h.mouse_encoding = if state { 1 } else { 0 },
        1006 => {
            h.mouse_tracking_mode = if state { 3 } else { 0 };
            h.sgr_pixels_mode = false;
        },
        1007 => {},
        1015 => h.mouse_tracking_mode = if state { 4 } else { 0 },
        1016 => h.sgr_pixels_mode = state,
        1035 => {},
        1036 => h.alt_sends_escape = state,
        1039 => h.alt_sends_escape = state,
        2004 => h.bracketed_paste_mode = state,
        2026 => {
            h.sync_output = state;
            h.grid.sync_output = state;
        },
        2027 => {},
        2031 => h.color_scheme_report = state,
        2048 => h.inband_resize = state,
        _ => {},
    }
}
