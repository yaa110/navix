use zepix_vte::CursorShape;

use crate::term::vte::{csi::params::CsiParams, handler::TermHandler};

pub fn modify_other_keys(handler: &mut TermHandler, params: &[u16]) {
    if params.is_empty() {
        return;
    }
    match params[0] {
        0 => handler.keyboard.modify_other_keys = zepix_vte::ModifyOtherKeys::Off,
        1 => handler.keyboard.modify_other_keys = zepix_vte::ModifyOtherKeys::CursorKeys,
        2 => handler.keyboard.modify_other_keys = zepix_vte::ModifyOtherKeys::FunctionKeys,
        4 => {
            let sub = if params.len() > 1 { params[1] } else { 0 };
            handler.keyboard.modify_other_keys = match sub {
                0 => zepix_vte::ModifyOtherKeys::Off,
                2 => zepix_vte::ModifyOtherKeys::OtherKeysNumeric,
                _ => zepix_vte::ModifyOtherKeys::OtherKeysAll,
            };
        },
        _ => {},
    }
}

pub fn set_cursor_shape(handler: &mut TermHandler, params: &CsiParams) {
    handler.cursor.shape = match params.get(0, 0) {
        0 | 1 => CursorShape::BlinkingBlock,
        2 => CursorShape::SteadyBlock,
        3 => CursorShape::BlinkingUnderline,
        4 => CursorShape::SteadyUnderline,
        5 => CursorShape::BlinkingBar,
        6 => CursorShape::SteadyBar,
        _ => CursorShape::Default,
    };
}

pub fn save_cursor(handler: &mut TermHandler, params: &CsiParams) {
    use crate::term::vte::types::{MODE_LR_MARGIN, SavedState};
    if handler.modes & MODE_LR_MARGIN != 0 {
        let left = params.get(0, 1).saturating_sub(1) as usize;
        let right = params.get(1, handler.grid.cols() as u16).saturating_sub(1) as usize;
        handler.grid.set_margins(left, right);
    }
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
}

pub fn restore_cursor(handler: &mut TermHandler, _params: &CsiParams) {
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
}
