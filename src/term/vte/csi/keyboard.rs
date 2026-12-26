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
    use crate::term::vte::types::MODE_LR_MARGIN;
    if handler.modes & MODE_LR_MARGIN != 0 {
        let left = params.get(0, 1).saturating_sub(1) as usize;
        let right = params.get(1, handler.grid.cols() as u16).saturating_sub(1) as usize;
        handler.grid.set_margins(left, right);
        return;
    }
    crate::term::vte::esc::save_cursor_state(handler);
}

pub fn restore_cursor(handler: &mut TermHandler, _params: &CsiParams<'_>) {
    crate::term::vte::esc::restore_cursor_state(handler);
}
