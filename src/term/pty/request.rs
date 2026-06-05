use std::{
    sync::{Arc, OnceLock, atomic::AtomicU64},
    thread::Thread,
};

use zepix_pty::PtyId;

use crate::{collections::RingReadHalf, term::ScrollbackBuffer};

/// Command sent from the GUI thread to a worker thread.
#[derive(Debug)]
pub enum PtyRequest {
    Create(CreateRequestPayload),
    Close(PtyId),
    Resize(ResizeRequestPayload),
}

/// The payload for pty creation request.
#[derive(Debug)]
pub struct CreateRequestPayload {
    pub command: Box<str>,
    pub args: Box<[Box<str>]>,
    pub envs: Box<[(Box<str>, Box<str>)]>,
    pub login: bool,
    pub cols: u16,
    pub rows: u16,
    pub integration: Box<str>,
    pub reader: RingReadHalf,
    pub result: Arc<AtomicU64>,
    pub scrollback: Arc<OnceLock<Arc<ScrollbackBuffer>>>,
    pub scrollback_capacity: usize,
    pub cell_width: f32,
    pub cell_height: f32,
    pub parked_thread: Thread,
}

/// The payload for pty resize request.
#[derive(Debug)]
pub struct ResizeRequestPayload {
    pub pty_id: PtyId,
    pub cols: u16,
    pub rows: u16,
}
