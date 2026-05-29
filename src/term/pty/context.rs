use navix_vte::parser::ParserState;

use crate::{collections::RingReadHalf, term::vte::handler::TermHandler};

/// Per-device state held by the worker thread.
pub struct PtyContext {
    pub parser_state: ParserState,
    pub reader: RingReadHalf,
    pub handler: TermHandler,
    pub pending_sync_data: Vec<u8>,
}
