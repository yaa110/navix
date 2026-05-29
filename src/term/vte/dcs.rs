use crate::term::vte::handler::TermHandler;

const DCS_BUFFER_MAX: usize = 8 * 1024 * 1024;

pub fn dispatch_hook(
    handler: &mut TermHandler,
    _params: &[u16],
    _subparams: u32,
    intermediates: &[u8],
    _final_byte: char,
) {
    handler.dcs_buf.clear();
    handler.dcs_intermediates_len = intermediates.len().min(2);
    if handler.dcs_intermediates_len > 0 {
        handler.dcs_intermediates[0] = intermediates[0];
    }
    if handler.dcs_intermediates_len > 1 {
        handler.dcs_intermediates[1] = intermediates[1];
    }
}

pub fn dispatch_put(handler: &mut TermHandler, byte: u8) {
    if handler.dcs_buf.len() < DCS_BUFFER_MAX {
        handler.dcs_buf.push(byte);
    }
}

pub fn dispatch_unhook(handler: &mut TermHandler) {
    if handler.dcs_intermediates_len > 0 && handler.dcs_intermediates[0] == b'+' {
        let caps = "TN;RGBC;AX;XT";
        let response = format!("\x1bP+r{}\x1b\\", caps);
        handler.queue_response_always(response.as_bytes());
    } else if handler.dcs_intermediates_len > 0 && handler.dcs_intermediates[0] == b'$' {
        let kind = if handler.dcs_buf.starts_with(b"r") {
            handler
                .dcs_buf
                .get(1..)
                .and_then(|d| String::from_utf8_lossy(d).parse::<u16>().ok())
        } else {
            None
        };
        if let Some(kind) = kind {
            handler.respond_decrqss(kind);
        }
    }

    handler.dcs_buf.clear();
}
