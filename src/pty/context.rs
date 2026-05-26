use crate::collections::RingReadHalf;
use navix_vte::parser::ParserState;

/// Per-device state held by the worker thread.
pub struct PtyContext {
    pub parser_state: ParserState,
    pub reader: RingReadHalf,
}
