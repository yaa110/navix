use crate::term::vte::{
    csi::params::CsiParams,
    handler::TermHandler,
    types::{MODE_INSERT, MODE_NEWLINE},
};

pub fn set_mode(handler: &mut TermHandler, params: &CsiParams<'_>) {
    if params.has_intermediate(b'?') {
        for &p in params.params {
            crate::term::vte::mode::set(handler, p, true);
        }
    } else if params.intermediates.is_empty() {
        for &p in params.params {
            set_ansi_mode(handler, p, true);
        }
    }
}

pub fn reset_mode(handler: &mut TermHandler, params: &CsiParams<'_>) {
    if params.has_intermediate(b'?') {
        for &p in params.params {
            crate::term::vte::mode::set(handler, p, false);
        }
    } else if params.intermediates.is_empty() {
        for &p in params.params {
            set_ansi_mode(handler, p, false);
        }
    }
}

fn set_ansi_mode(handler: &mut TermHandler, mode: u16, state: bool) {
    match mode {
        4 => {
            if state {
                handler.modes |= MODE_INSERT;
            } else {
                handler.modes &= !MODE_INSERT;
            }
            handler.grid.insert_mode = state;
            handler.grid.alt.state.insert_mode = state;
        },
        20 => {
            if state {
                handler.modes |= MODE_NEWLINE;
            } else {
                handler.modes &= !MODE_NEWLINE;
            }
        },
        _ => {},
    }
}
