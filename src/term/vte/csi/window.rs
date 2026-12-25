use crate::term::vte::{csi::params::CsiParams, handler::TermHandler};

pub fn window_manipulation(handler: &mut TermHandler, params: &CsiParams<'_>) {
    let cmd = params.get(0, 0);
    let rest: Vec<u16> = params.params.iter().skip(1).copied().collect();
    match cmd {
        14 => {
            let h = (handler.grid.rows() as f32 * handler.grid.cell_height) as u32;
            let w = (handler.grid.cols() as f32 * handler.grid.cell_width) as u32;
            let r = format!("\x1b[4;{};{}t", h, w);
            handler.queue_response(r.as_bytes());
        },
        16 => {
            let r = format!(
                "\x1b[6;{};{}t",
                handler.cell_height() as u16,
                handler.cell_width() as u16
            );
            handler.queue_response(r.as_bytes());
        },
        18 => {
            let r = format!("\x1b[8;{};{}t", handler.grid.rows(), handler.grid.cols());
            handler.queue_response(r.as_bytes());
        },
        22 => {
            let sub = params.params.get(1).copied().unwrap_or(0);
            if sub == 0 || sub == 2 {
                handler
                    .window
                    .title_stack
                    .push(handler.window.title.clone());
            } else if sub == 1 {
                handler
                    .window
                    .title_stack
                    .push(handler.window.icon_name.clone());
            }
        },
        23 => {
            let sub = params.params.get(1).copied().unwrap_or(0);
            if (sub == 0 || sub == 1 || sub == 2)
                && let Some(t) = handler.window.title_stack.pop()
            {
                if sub == 1 {
                    handler.window.icon_name = t;
                } else {
                    handler.window.title = t;
                }
            }
        },
        1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 15 | 19 | 20 | 21 | 24 => {
            handler.window.manipulation_pending = Some((cmd, rest));
        },
        _ => {},
    }
}
