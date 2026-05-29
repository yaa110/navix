use crate::{
    constants::{MAX_INTERMEDIATES, MAX_PARAMS},
    state::State,
};

/// Opaque state of the VT parser.
///
/// This struct must be preserved between calls to `parse` to maintain
/// the continuity of escape sequences and multi-byte characters.
#[derive(Debug, Clone, Default)]
pub struct ParserState {
    pub(crate) state: State,
    pub(crate) params: [u16; MAX_PARAMS],
    pub(crate) params_len: usize,
    pub(crate) subparams: u32,
    pub(crate) intermediates: [u8; MAX_INTERMEDIATES],
    pub(crate) intermediates_len: usize,
    pub(crate) utf8_buffer: [u8; 4],
    pub(crate) utf8_len: usize,
    pub(crate) utf8_needed: usize,
}

impl ParserState {
    /// Creates a new parser state in the initial (Ground) state.
    pub const fn new() -> Self {
        ParserState {
            state: State::Ground,
            params: [0; MAX_PARAMS],
            params_len: 0,
            subparams: 0,
            intermediates: [0; MAX_INTERMEDIATES],
            intermediates_len: 0,
            utf8_buffer: [0; 4],
            utf8_len: 0,
            utf8_needed: 0,
        }
    }

    /// Returns true if the parser is currently in the initial state.
    pub fn is_ground(&self) -> bool {
        (self.state as u8) == 0
    }
}
