use navix_vte::CursorShape;

use crate::term::vte::{csi::params::CsiParams, handler::TermHandler};

pub fn modify_other_keys(handler: &mut TermHandler, params: &[u16]) {
    if params.is_empty() {
        return;
    }
    match params[0] {
        0 => handler.keyboard.modify_other_keys = navix_vte::ModifyOtherKeys::Off,
        1 => handler.keyboard.modify_other_keys = navix_vte::ModifyOtherKeys::CursorKeys,
        2 => handler.keyboard.modify_other_keys = navix_vte::ModifyOtherKeys::FunctionKeys,
        4 => {
            let sub = if params.len() > 1 { params[1] } else { 0 };
            handler.keyboard.modify_other_keys = match sub {
                0 => navix_vte::ModifyOtherKeys::Off,
                2 => navix_vte::ModifyOtherKeys::OtherKeysNumeric,
                _ => navix_vte::ModifyOtherKeys::OtherKeysAll,
            };
        },
        _ => {},
    }
}

pub fn set_cursor_shape(handler: &mut TermHandler, params: &CsiParams<'_>) {
    handler.cursor.shape = match params.get(0, 0) {
        0 => CursorShape::Default,
        1 => CursorShape::BlinkingBlock,
        2 => CursorShape::SteadyBlock,
        3 => CursorShape::BlinkingUnderline,
        4 => CursorShape::SteadyUnderline,
        5 => CursorShape::BlinkingBar,
        6 => CursorShape::SteadyBar,
        _ => CursorShape::Default,
    };
}

pub fn save_cursor(handler: &mut TermHandler, params: &CsiParams<'_>) {
    use crate::term::vte::types::{MODE_LR_MARGIN, SavedState};
    if handler.modes & MODE_LR_MARGIN != 0 {
        let left = params.get(0, 1).saturating_sub(1) as usize;
        let right = params.get(1, handler.grid.cols() as u16).saturating_sub(1) as usize;
        handler.grid.set_margins(left, right);
        return;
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
    handler.saved.clear();
    handler.saved.push(SavedState {
        col: handler.grid.cursor.col,
        row,
        sgr: handler.sgr.clone(),
        charset: handler.charset.clone(),
        origin_mode: handler.modes & crate::term::vte::types::MODE_ORIGIN != 0,
        auto_wrap: handler.grid.auto_wrap,
        pending_wrap: handler.grid.cursor.pending_wrap,
    });
    handler.grid.save_cursor();
}

pub fn restore_cursor(handler: &mut TermHandler, _params: &CsiParams<'_>) {
    if let Some(s) = handler.saved.last().cloned() {
        handler.sgr = s.sgr;
        handler.grid.set_erase_bg(handler.sgr.bg);
        let col = s.col.min(handler.grid.cols().saturating_sub(1));
        handler.grid.cursor.col = col;
        handler.grid.cursor.pending_wrap = false;
        if handler.grid.is_alt {
            let row = s.row.min(handler.grid.alt.rows.saturating_sub(1));
            handler.grid.cursor.row = row;
            handler.grid.alt.state.cursor_col = col;
            handler.grid.alt.state.cursor_row = row;
            handler.grid.alt.state.pending_wrap = false;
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
}
