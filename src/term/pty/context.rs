use std::sync::{Arc, RwLock};

use zepix_vte::parser::ParserState;

use crate::{
    collections::RingReadHalf,
    term::{
        scrollback::{CellExtra, ScrollbackBuffer},
        vte::handler::TermHandler,
    },
};

pub struct PtyContext {
    pub parser_state: ParserState,
    pub reader: RingReadHalf,
    pub handler: TermHandler,
    /// Shared scrollback source updated on every resize so the GUI can
    /// always access the latest scrollback buffer after a resize.
    pub scrollback_source: Arc<RwLock<Arc<ScrollbackBuffer>>>,
    /// Shared copy of the grid's extra_table (combining char data).
    /// The worker publishes a snapshot here after each VTE output batch.
    pub extra_table_source: Arc<RwLock<Vec<CellExtra>>>,
    /// Unsent input bytes buffered when the PTY write queue returns WouldBlock.
    pub pending_write: Vec<u8>,
}
