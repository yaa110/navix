use crate::collections::RingReadHalf;
use crate::term::vte::handler::TermHandler;
use navix_vte::parser::ParserState;

/// Per-device state held by the worker thread.
pub struct PtyContext {
    pub parser_state: ParserState,
    pub reader: RingReadHalf,
    pub handler: TermHandler,
    pub pending_sync_data: Vec<u8>,
}
