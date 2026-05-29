use crate::term::vte::handler::TermHandler;

pub fn dispatch_hook(
    h: &mut TermHandler,
    _params: &[u16],
    intermediates: &[u8],
    _final_byte: char,
) {
    h.dcs_buf.clear();
    h.dcs_intermediates = intermediates.to_vec();
}

pub fn dispatch_put(h: &mut TermHandler, byte: u8) {
    h.dcs_buf.push(byte);
}

pub fn dispatch_unhook(h: &mut TermHandler) {
    let data = std::mem::take(&mut h.dcs_buf);
    let ints = std::mem::take(&mut h.dcs_intermediates);

    if ints.first() == Some(&b'+') {
        let body = if data.len() > 1 && data[0] == b'q' {
            &data[1..]
        } else {
            &data
        };
        let caps = "TN;RGBC;AX;XT";
        let response = format!("\x1bP+r{}\x1b\\", caps);
        h.queue_response_always(response.as_bytes());
        let _ = body;
        return;
    }

    if ints.first() == Some(&b'$') {
        let _kind = if data.starts_with(b"r") {
            data.get(1..)
                .and_then(|d| String::from_utf8_lossy(d).parse::<u16>().ok())
        } else {
            None
        };
        if let Some(kind) = _kind {
            h.respond_decrqss(kind);
        }
        return;
    }
}
