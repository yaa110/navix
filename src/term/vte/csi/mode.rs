use crate::term::vte::{csi::params::CsiParams, handler::TermHandler, types::MODE_APP_CURSOR};

pub fn set_mode(handler: &mut TermHandler, params: &CsiParams) {
    for &p in &params.params {
        if params.intermediates.is_empty() || params.has_intermediate(b'?') {
            crate::term::vte::mode::set(handler, p, true);
        } else if p == 1 {
            handler.modes |= MODE_APP_CURSOR;
        }
    }
}

pub fn reset_mode(handler: &mut TermHandler, params: &CsiParams) {
    for &p in &params.params {
        if params.intermediates.is_empty() || params.has_intermediate(b'?') {
            crate::term::vte::mode::set(handler, p, false);
        } else if p == 1 {
            handler.modes &= !MODE_APP_CURSOR;
        }
    }
}
