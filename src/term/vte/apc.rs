use crate::term::vte::handler::TermHandler;

pub struct ApcState {
    pub buf: Vec<u8>,
}

impl Default for ApcState {
    fn default() -> Self {
        Self {
            buf: Vec::with_capacity(256),
        }
    }
}

pub fn dispatch_start(h: &mut TermHandler) {
    h.apc_state = ApcState::default();
}

pub fn dispatch_put(h: &mut TermHandler, byte: u8) {
    h.apc_state.buf.push(byte);
}

pub fn dispatch_end(h: &mut TermHandler) {
    let data = std::mem::take(&mut h.apc_state.buf);
    if data.is_empty() {
        return;
    }

    if data.first() == Some(&b'G') {
        let payload = String::from_utf8_lossy(&data[1..]);
        if payload.contains("q=1") || payload.contains("q=2") {
            h.queue_response_always(b"\x1b_Ga=t;OK\x1b\\");
            h.queue_response_always(b"\x1b_Ga=T;OK\x1b\\");
            h.queue_response_always(b"\x1b_Ga=p;OK\x1b\\");
            h.queue_response_always(b"\x1b_Ga=d;OK\x1b\\");
            h.queue_response_always(b"\x1b_Ga=q;OK\x1b\\");
        }
        if payload.contains("t=T") || payload.starts_with("a=t,") {
            h.queue_response_always(b"\x1b_Gi=1;OK\x1b\\");
        }
    }
}
