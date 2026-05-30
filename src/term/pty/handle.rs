use std::{os::fd::RawFd, sync::Arc};

use navix_pty::{Error, Pid, PtyId};

use crate::{collections::RingWriteHalf, term::pty::ThreadPool};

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
    pub wake_fd: RawFd,
    pub writer: RingWriteHalf,
    pub pid: Pid,
    pub(super) pool: Arc<ThreadPool>,
}

impl PtyHandle {
    /// Writes user input (keyboard, mouse escape sequences, paste) to the PTY.
    ///
    /// This pushes data to a lock-free SPSC ring buffer and wakes the owning
    /// worker thread. The worker thread's event loop will drain the buffer and
    /// write to the PTY primary FD.
    pub fn write(&self, data: &[u8]) -> anyhow::Result<()> {
        self.writer.write(data)?;
        let buf = [1u8; 1];
        loop {
            let n = unsafe { libc::write(self.wake_fd, buf.as_ptr() as *const libc::c_void, 1) };
            if n < 0 {
                if std::io::Error::last_os_error().raw_os_error().unwrap_or(0) == libc::EINTR {
                    continue;
                }
                return Err(Error::os_error().into());
            }
            break;
        }
        Ok(())
    }
}

impl Drop for PtyHandle {
    fn drop(&mut self) {
        let _ = self.pool.close(self);
    }
}
