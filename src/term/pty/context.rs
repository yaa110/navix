use std::sync::{Arc, RwLock};

use navix_vte::parser::ParserState;

use crate::{
    collections::RingReadHalf,
    term::{
        pty::PtyProcessInfo,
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
    /// Last published `extra_table.len()` so high-throughput output skips
    /// `RwLock::write` + `Vec::clone_from` whenever `extra_table` is unchanged.
    pub published_extra_len: usize,
    /// Last published OSC 0/2 window title so title changes only lock on delta.
    pub published_title: String,
    /// Last published OSC 7 working directory URI so updates only lock on delta.
    pub published_working_dir: Option<String>,
    /// Last published Kitty graphics generation counter.
    pub published_kitty_gen: u64,
    /// Last published OSC 8 hyperlink map length so updates only lock on delta.
    pub published_hyperlink_len: usize,
    /// Last published OSC 133 semantic_zones length so prompt rows only lock on delta.
    pub published_prompt_len: usize,
    /// Last published `grid.sync_completed_gen` so back-to-back DEC 2026
    /// synchronized frames still publish at frame cadence even when the next
    /// `CSI ? 2026 h` begins immediately inside the same read batch.
    pub published_sync_gen: u64,
    /// Unsent input bytes buffered when the PTY write queue returns WouldBlock.
    pub pending_write: Vec<u8>,
    pub process_info: Arc<PtyProcessInfo>,
}
