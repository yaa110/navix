use crate::term::vte::{csi::params::CsiParams, handler::TermHandler};

pub fn window_manipulation(handler: &mut TermHandler, params: &CsiParams) {
    let cmd = params.get(0, 0);
    let rest: Vec<u16> = params.params.iter().skip(1).copied().collect();
    match cmd {
        14 => {
            let r = format!(
                "\x1b[4;{};{}t",
                handler.grid.rows(),
                handler.grid.cell_height as u16
            );
            handler.queue_response(r.as_bytes());
        },
        16 => {
            let r = format!(
                "\x1b[6;{};{}t",
                handler.cell_width() as u16,
                handler.cell_height() as u16
            );
            handler.queue_response(r.as_bytes());
        },
        18 => {
            let r = format!("\x1b[8;{};{}t", handler.grid.rows(), handler.grid.cols());
            handler.queue_response(r.as_bytes());
        },
        22 if !params.params.is_empty() => {
            if params.params[0] == 0 {
                handler
                    .window
                    .title_stack
                    .push(handler.window.title.clone());
            } else if params.params[0] == 1 {
                handler
                    .window
                    .title_stack
                    .push(handler.window.icon_name.clone());
            }
        },
        23 if !params.params.is_empty() => {
            let opt_t = if params.params[0] == 0 || params.params[0] == 1 {
                handler.window.title_stack.pop()
            } else {
                None
            };
            if let Some(t) = opt_t {
                if params.params[0] == 0 {
                    handler.window.title = t;
                } else {
                    handler.window.icon_name = t;
                }
            }
        },
        1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 15 | 19 | 20 | 21 | 24 => {
            handler.window.manipulation_pending = Some((cmd, rest));
        },
        _ => {},
    }
}
