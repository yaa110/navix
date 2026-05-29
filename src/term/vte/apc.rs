use crate::term::vte::handler::TermHandler;

const APC_STATED_CAP: usize = 1024;
const APC_BUFFER_MAX: usize = 8 * 1024 * 1024;

pub struct ApcState {
    pub buf: Vec<u8>,
}

impl Default for ApcState {
    fn default() -> Self {
        Self {
            buf: Vec::with_capacity(APC_STATED_CAP),
        }
    }
}

pub fn dispatch_start(handler: &mut TermHandler) {
    handler.apc_state.buf.clear();
}

pub fn dispatch_put(handler: &mut TermHandler, byte: u8) {
    if handler.apc_state.buf.len() < APC_BUFFER_MAX {
        handler.apc_state.buf.push(byte);
    }
}

pub fn dispatch_end(handler: &mut TermHandler) {
    if handler.apc_state.buf.is_empty() {
        return;
    }
    handler.apc_state.buf.clear();
}
