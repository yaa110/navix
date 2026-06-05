use std::{os::fd::RawFd, sync::Arc};

use zepix_pty::PtyId;

use crate::{
    collections::RingWriteHalf,
    term::{ScrollbackBuffer, pty::ThreadPool},
};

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
    pub scrollback: Arc<ScrollbackBuffer>,
    pub(super) pool: Arc<ThreadPool>,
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
    pub fn write(&self, data: &[u8]) -> anyhow::Result<()> {
        self.writer.write(data)?;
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
        Ok(())
    }
}

impl Drop for PtyHandle {
    fn drop(&mut self) {
        let _ = self.pool.close(self);
    }
}
