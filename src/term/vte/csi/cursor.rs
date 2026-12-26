use crate::term::vte::{csi::params::CsiParams, handler::TermHandler};

pub fn cursor_up(handler: &mut TermHandler, params: &CsiParams<'_>) {
    handler.grid.move_cursor_up(params.get(0, 1) as usize);
}

pub fn cursor_down(handler: &mut TermHandler, params: &CsiParams<'_>) {
    handler.grid.move_cursor_down(params.get(0, 1) as usize);
}

pub fn cursor_forward(handler: &mut TermHandler, params: &CsiParams<'_>) {
    handler.grid.move_cursor_forward(params.get(0, 1) as usize);
}

pub fn cursor_backward(handler: &mut TermHandler, params: &CsiParams<'_>) {
    handler.grid.move_cursor_backward(params.get(0, 1) as usize);
}

pub fn cursor_next_line(handler: &mut TermHandler, params: &CsiParams<'_>) {
    handler.grid.move_cursor_down(params.get(0, 1) as usize);
    handler.grid.carriage_return();
}

pub fn cursor_prev_line(handler: &mut TermHandler, params: &CsiParams<'_>) {
    handler.grid.move_cursor_up(params.get(0, 1) as usize);
    handler.grid.carriage_return();
}

pub fn cursor_horizontal_absolute(handler: &mut TermHandler, params: &CsiParams<'_>) {
    let col = params.get(0, 1).saturating_sub(1);
    handler.grid.move_cursor_col(col as usize);
}

pub fn cursor_position(handler: &mut TermHandler, params: &CsiParams<'_>) {
    use crate::term::vte::types::MODE_ORIGIN;
    let row = params.cursor_row().saturating_sub(1);
    let col = params.cursor_col().saturating_sub(1);
    if handler.modes & MODE_ORIGIN != 0 {
        let target_row =
            (handler.grid.scroll_region_top + row as usize).min(handler.grid.scroll_region_bottom);
        let target_col = if handler.grid.use_margins {
            (handler.grid.margin_left + col as usize).min(handler.grid.margin_right)
        } else {
            col as usize
        };
        handler.grid.move_cursor_row(target_row);
        handler.grid.move_cursor_col(target_col);
    } else {
        handler.grid.move_cursor_row(row as usize);
        handler.grid.move_cursor_col(col as usize);
    }
}

pub fn cursor_vertical_absolute(handler: &mut TermHandler, params: &CsiParams<'_>) {
    use crate::term::vte::types::MODE_ORIGIN;
    let row = params.get(0, 1).saturating_sub(1);
    if handler.modes & MODE_ORIGIN != 0 {
        let target =
            (handler.grid.scroll_region_top + row as usize).min(handler.grid.scroll_region_bottom);
        handler.grid.move_cursor_row(target);
    } else {
        handler.grid.move_cursor_row(row as usize);
    }
}

pub fn cursor_forward_tab(handler: &mut TermHandler, params: &CsiParams<'_>) {
    let n = params.get(0, 1).max(1) as usize;
    for _ in 0..n {
        handler.grid.tab_next();
    }
}

pub fn cursor_backward_tab(handler: &mut TermHandler, params: &CsiParams<'_>) {
    let n = params.get(0, 1).max(1) as usize;
    for _ in 0..n {
        handler.grid.tab_prev();
    }
}
