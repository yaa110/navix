use navix_vte::parser::ParserState;

use crate::{collections::RingReadHalf, term::vte::handler::TermHandler};

pub struct PtyContext {
    pub parser_state: ParserState,
    pub reader: RingReadHalf,
    pub handler: TermHandler,
}
