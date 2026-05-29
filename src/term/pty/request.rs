use std::sync::{Arc, atomic::AtomicU64};

use navix_pty::PtyId;

use crate::collections::RingReadHalf;

/// Command sent from the GUI thread to a worker thread.
#[derive(Debug)]
pub enum PtyRequest {
    Create {
        command: Box<str>,
        args: Box<[Box<str>]>,
        envs: Box<[(Box<str>, Box<str>)]>,
        login: bool,
        cols: u16,
        rows: u16,
        integration: Box<str>,
        reader: RingReadHalf,
        result: Arc<AtomicU64>,
        scrollback_capacity: usize,
        cell_width: f32,
        cell_height: f32,
    },
    Close {
        pty_id: PtyId,
    },
    Resize {
        pty_id: PtyId,
        cols: u16,
        rows: u16,
    },
}
