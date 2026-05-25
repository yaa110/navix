use crate::{
    Handler,
    parser::{ParserContext, ParserState},
};

/// Process a byte stream, a dispatching actions to the handler.
///
/// This is the main entry point for parsing VT sequences.
/// Returns a new `ParserState` that can be used for subsequent calls.
///
/// # Arguments
///
/// * `state` - The current parser state (can be `ParserState::new()` for fresh parsing)
/// * `data` - The input bytes to parse
/// * `handler` - A mutable reference to your handler implementation
///
/// # Returns
///
/// A new `ParserState` representing the state after parsing the input.
///
/// # Example
///
/// ```rust,no_run
/// # use vt_parser::{parse, Handler, ParserState};
/// # struct MyHandler;
/// # impl Handler for MyHandler {
/// #     fn print(&mut self, _c: char) {}
/// #     fn execute(&mut self, _byte: u8) {}
/// #     fn csi_dispatch(&mut self, _params: &[u16], _intermediates: &[u8], _final_byte: char) {}
/// #     fn esc_dispatch(&mut self, _intermediates: &[u8], _final_byte: char) {}
/// #     fn osc_start(&mut self) {}
/// #     fn osc_put(&mut self, _byte: u8) {}
/// #     fn osc_end(&mut self) {}
/// #     fn dcs_hook(&mut self, _params: &[u16], _intermediates: &[u8], _final_byte: char) {}
/// #     fn dcs_put(&mut self, _byte: u8) {}
/// #     fn dcs_unhook(&mut self) {}
/// #     fn apc_start(&mut self) {}
/// #     fn apc_put(&mut self, _byte: u8) {}
/// #     fn apc_end(&mut self) {}
/// # }
/// let mut state = ParserState::new();
/// let mut handler = MyHandler;
/// # let input = b"Hello";
///
/// state = parse(&state, input, &mut handler);
/// ```
pub fn parse<H: Handler>(state: &ParserState, data: &[u8], handler: &mut H) -> ParserState {
    let mut parser = ParserContext::from_state(state);
    parser.process(data, handler);
    parser.into_state()
}
