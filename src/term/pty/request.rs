use std::{
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, AtomicU64},
    },
    thread::Thread,
};

use navix_pty::PtyId;

use crate::{
    collections::RingReadHalf,
    term::{
        pty::PtyProcessInfo,
        scrollback::{CellExtra, ScrollbackBuffer},
        vte::state::KittyFrameData,
    },
};

/// Command sent from the GUI thread to a worker thread.
#[derive(Debug)]
pub enum PtyRequest {
    Create(CreateRequestPayload),
    Close(PtyId),
    Resize(ResizeRequestPayload),
    /// Clear visible screen and scrollback history (emulator action).
    Clear(PtyId),
    /// Hard reset terminal state (emulator action).
    Reset(PtyId),
    /// Prepend restored scrollback history lines above existing grid content.
    PreloadHistory(PreloadHistoryPayload),
}

/// Payload for asynchronously preloading scrollback history into a PTY.
#[derive(Debug)]
pub struct PreloadHistoryPayload {
    pub pty_id: PtyId,
    pub lines: Vec<String>,
    pub kitty_images: Option<KittyFrameData>,
    pub done: Arc<AtomicBool>,
}

/// The payload for pty creation request.
#[derive(Debug)]
pub struct CreateRequestPayload {
    pub command: Box<str>,
    pub args: Box<[Box<str>]>,
    pub envs: Box<[(Box<str>, Box<str>)]>,
    pub cwd: Option<Box<str>>,
    pub login: bool,
    pub cols: u16,
    pub rows: u16,
    pub reader: RingReadHalf,
    pub result: Arc<AtomicU64>,
    pub scrollback_source: Arc<RwLock<Arc<ScrollbackBuffer>>>,
    /// Shared extra table – the worker publishes its `CellExtra` entries here
    /// after every VTE output batch so the renderer can resolve combining chars.
    pub extra_table_source: Arc<RwLock<Vec<CellExtra>>>,
    pub scrollback_capacity: usize,
    pub cell_width: f32,
    pub cell_height: f32,
    pub process_info: Arc<PtyProcessInfo>,
    pub parked_thread: Thread,
}

/// The payload for pty resize request.
#[derive(Debug)]
pub struct ResizeRequestPayload {
    pub pty_id: PtyId,
    pub cols: u16,
    pub rows: u16,
}
