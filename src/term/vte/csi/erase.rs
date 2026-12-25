use crate::term::vte::{csi::params::CsiParams, handler::TermHandler, types::MODE_PROTECT};

pub fn erase_display(handler: &mut TermHandler, params: &CsiParams<'_>) {
    if params.has_intermediate(b'?') {
        handler.modes |= MODE_PROTECT;
    }
    let mode = params.get(0, 0);
    handler.grid.erase_display(mode);
    if mode == 2 || mode == 3 {
        handler
            .graphics
            .clear_screen_placements(handler.grid.is_alt);
    }
    if handler.modes & MODE_PROTECT != 0 {
        handler.modes &= !MODE_PROTECT;
    }
}

pub fn erase_line(handler: &mut TermHandler, params: &CsiParams<'_>) {
    if params.has_intermediate(b'?') {
        handler.modes |= MODE_PROTECT;
    }
    handler.grid.erase_line(params.get(0, 0));
    if handler.modes & MODE_PROTECT != 0 {
        handler.modes &= !MODE_PROTECT;
    }
}

pub fn erase_chars(handler: &mut TermHandler, params: &CsiParams<'_>) {
    handler.grid.erase_chars(params.get(0, 1) as usize);
}

pub fn insert_lines(handler: &mut TermHandler, params: &CsiParams<'_>) {
    handler.grid.insert_lines(params.get(0, 1) as usize);
}

pub fn delete_lines(handler: &mut TermHandler, params: &CsiParams<'_>) {
    handler.grid.delete_lines(params.get(0, 1) as usize);
}

pub fn delete_chars(handler: &mut TermHandler, params: &CsiParams<'_>) {
    handler.grid.delete_chars(params.get(0, 1) as usize);
}

pub fn insert_chars(handler: &mut TermHandler, params: &CsiParams<'_>) {
    handler.grid.insert_chars(params.get(0, 1) as usize);
}
