use crate::term::vte::{apc, types::OscState};

/// Tracks escape sequence parsing state.
/// Each variant (OSC, APC, DCS, etc.) accumulates into its own buffer
/// while being parsed by the VTE state machine.
#[derive(Default)]
pub struct ParserState {
    pub osc: OscState,
    pub apc: apc::ApcState,
    pub dcs_buf: Vec<u8>,
    pub dcs_intermediates: [u8; 2],
    pub dcs_intermediates_len: u8,
}
