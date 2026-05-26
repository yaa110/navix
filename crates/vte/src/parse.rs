use crate::{
    Handler,
    parser::{ParserContext, ParserState},
};

/// Parses a byte stream and dispatches terminal actions to the provided handler.
///
/// This is the primary entry point for the VT parser. It takes the current
/// state, a data chunk, and a handler implementation, returning the updated
/// state.
pub fn parse<H: Handler>(state: &ParserState, data: &[u8], handler: &mut H) -> ParserState {
    let mut parser = ParserContext::from_state(state);
    parser.process(data, handler);
    parser.into_state()
}
