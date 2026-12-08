use std::{
    cell::Cell,
    os::fd::RawFd,
    sync::{Arc, RwLock},
};

use zepix_pty::PtyId;

use crate::{
    collections::RingWriteHalf,
    term::{
        pty::ThreadPool,
        scrollback::{CellExtra, ScrollbackBuffer},
    },
};

/// Selection state for a terminal pane.
///
/// Only accessed from the GUI thread, so `Cell` is sufficient.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SelectionMode {
    Char,
    Word,
    Line,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Selection {
    pub active: bool,
    pub anchor_row: usize,
    pub anchor_col: usize,
    pub extent_row: usize,
    pub extent_col: usize,
    pub mode: SelectionMode,
}

impl Selection {
    pub fn new() -> Self {
        Self {
            active: false,
            anchor_row: 0,
            anchor_col: 0,
            extent_row: 0,
            extent_col: 0,
            mode: SelectionMode::Char,
        }
    }

    /// Returns (start_row, start_col, end_row, end_col) with normalized ordering.
    pub fn normalized(&self) -> (usize, usize, usize, usize) {
        if self.anchor_row < self.extent_row
            || (self.anchor_row == self.extent_row && self.anchor_col <= self.extent_col)
        {
            (
                self.anchor_row,
                self.anchor_col,
                self.extent_row,
                self.extent_col,
            )
        } else {
            (
                self.extent_row,
                self.extent_col,
                self.anchor_row,
                self.anchor_col,
            )
        }
    }

    /// Returns true if the given (row, col) is within the selection.
    pub fn contains(&self, row: usize, col: usize) -> bool {
        if !self.active {
            return false;
        }
        let (sr, sc, er, ec) = self.normalized();
        if row < sr || row > er {
            return false;
        }
        if row == sr && col < sc {
            return false;
        }
        if row == er && col > ec {
            return false;
        }
        true
    }
}

impl Default for Selection {
    fn default() -> Self {
        Self::new()
    }
}

/// Unpacked cursor state read from the scrollback buffer.
#[derive(Debug, Clone, Copy, Default)]
pub struct CursorRenderState {
    pub row: usize,
    pub col: usize,
    pub shape: u8,
    pub visible: bool,
    /// Explicit application blink override (`CSI ?12`), if any.
    pub blink: Option<bool>,
}

/// External thread's reference to a single pty.
///
/// Writing input via [`write`] pushes bytes to a lock-free SPSC ring
/// buffer and wakes the owning worker thread. All PTY I/O happens on the
/// worker thread exclusively.
///
/// Dropping a [`PtyHandle`] automatically closes the PTY — the child
/// process group is killed and the worker is told to release the fd.
/// This is the RAII guard that prevents PTY leaks regardless of which
/// code path drops a pane (tab close, pane close, split, etc.).
#[derive(Debug)]
pub struct PtyHandle {
    pub pty_id: PtyId,
    pub thread_index: usize,
    pub waker: RawFd,
    pub writer: RingWriteHalf,
    /// Shared scrollback buffer that the worker updates on resize.
    /// The worker holds the same `RwLock` in `PtyContext` and replaces
    /// the `Arc` inside whenever the grid is resized.  The GUI reads
    /// the latest scrollback via `scrollback.read().unwrap_or_else(|e| e.into_inner())`.
    pub scrollback: Arc<RwLock<Arc<ScrollbackBuffer>>>,
    /// Shared copy of the grid's `extra_table` (combining char / underline
    /// colour data).  The worker publishes a snapshot here after every VTE
    /// output batch so the renderer can resolve `Cell::extra_index` without
    /// touching the worker thread's data.
    pub extra_table: Arc<RwLock<Vec<CellExtra>>>,
    pub(super) pool: Arc<ThreadPool>,
    pub selection: Cell<Selection>,
    pub is_selecting: Cell<bool>,
    /// Fractional scroll accumulator (in rows) for smooth mouse wheel/touchpad scrolling.
    /// GUI thread only.
    pub scroll_accum: Cell<f32>,
    pub(super) closed: std::sync::atomic::AtomicBool,
}

impl PtyHandle {
    /// Writes user input (keyboard, mouse escape sequences, paste) to the PTY.
    ///
    /// Data goes into the lock-free SPSC ring buffer first; that is the part
    /// the worker actually consumes. The byte we then write to the wake pipe
    /// is purely a low-latency hint that work is pending — the worker drains
    /// rings on every loop iteration regardless. So if the wake write itself
    /// fails (`EAGAIN` because the pipe is full, transient `EINTR`, etc.) we
    /// log and move on rather than tell the caller the write failed, because
    /// dropping the keystroke would be incorrect — it's already in the ring.
    pub fn write(&self, data: &[u8]) {
        self.writer.write(data);
        let buf = [1u8; 1];
        loop {
            let n = unsafe { libc::write(self.waker, buf.as_ptr() as *const libc::c_void, 1) };
            if n > 0 {
                break;
            }
            match std::io::Error::last_os_error().raw_os_error().unwrap_or(0) {
                libc::EINTR => continue,
                // Pipe full / closed / other: input is already in the ring;
                // the worker will pick it up on its next iteration.
                _ => break,
            }
        }
    }

    /// Drains clipboard data written by OSC 52 from the worker thread
    /// and pushes it to the OS clipboard. Returns true if data was synced.
    pub fn drain_clipboard(&self) -> bool {
        use std::sync::atomic::Ordering;
        let sb = self.scrollback.read().unwrap_or_else(|e| e.into_inner());
        if !sb.clipboard_pending.load(Ordering::Acquire) {
            return false;
        }
        let text = {
            let data = sb
                .clipboard_data
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            // Clear the flag while holding `clipboard_data` so a concurrent
            // OSC 52 write cannot be lost.
            sb.clipboard_pending.store(false, Ordering::Release);
            data.clone()
        };
        drop(sb);
        if !text.is_empty()
            && let Ok(mut clipboard) = arboard::Clipboard::new()
        {
            let _ = clipboard.set_text(text);
        }
        true
    }

    pub fn keyboard_encoder(&self) -> crate::term::KeyboardEncoder {
        let sb = self.scrollback.read().unwrap_or_else(|e| e.into_inner());
        crate::term::KeyboardEncoder::unpack(
            sb.keyboard_state.load(std::sync::atomic::Ordering::Acquire),
        )
    }

    /// Reads the latest cursor state published by the worker thread.
    pub fn cursor_state(&self) -> CursorRenderState {
        let sb = self.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let packed = sb.cursor_state.load(std::sync::atomic::Ordering::Acquire);
        CursorRenderState {
            row: (packed & 0xffffffff) as usize,
            col: ((packed >> 32) & 0xffff) as usize,
            shape: ((packed >> 48) & 0x7) as u8,
            visible: (packed >> 51) & 1 != 0,
            blink: ((packed >> 52) & 1 != 0).then_some((packed >> 53) & 1 != 0),
        }
    }

    /// Clears the visible screen and scrollback history (emulator-side).
    pub fn clear(&self) {
        let _ = self.pool.clear(self);
    }

    /// Performs a hard terminal reset (emulator-side).
    pub fn reset_terminal(&self) {
        let _ = self.pool.reset(self);
    }
}

impl Drop for PtyHandle {
    fn drop(&mut self) {
        let _ = self.pool.close(self);
    }
}
