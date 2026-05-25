use crate::state::State;

const MAX_PARAMS: usize = 16;
const MAX_INTERMEDIATES: usize = 2;

#[derive(Debug, Clone, Default)]
pub struct ParserState {
    pub state: State,
    pub params: [u16; MAX_PARAMS],
    pub params_len: usize,
    pub intermediates: [u8; MAX_INTERMEDIATES],
    pub intermediates_len: usize,
    pub utf8_buffer: [u8; 4],
    pub utf8_len: usize,
    pub utf8_needed: usize,
}

impl ParserState {
    pub const fn new() -> Self {
        ParserState {
            state: State::Ground,
            params: [0; MAX_PARAMS],
            params_len: 0,
            intermediates: [0; MAX_INTERMEDIATES],
            intermediates_len: 0,
            utf8_buffer: [0; 4],
            utf8_len: 0,
            utf8_needed: 0,
        }
    }

    pub fn is_ground(&self) -> bool {
        (self.state as u8) == 0
    }
}
