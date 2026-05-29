use std::os::fd::RawFd;

use navix_pty::{Error, PtyId};

use crate::collections::RingWriteHalf;

/// External thread's reference to a single pty.
///
/// Writing input via [`write`] pushes bytes to a lock-free SPSC ring
/// buffer and wakes the owning worker thread. All PTY I/O happens on the
/// worker thread exclusively.
#[derive(Debug, Clone)]
pub struct PtyHandle {
    pub pty_id: PtyId,
    pub thread_index: usize,
    pub wake_fd: RawFd,
    pub writer: RingWriteHalf,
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
        let result = unsafe { libc::write(self.wake_fd, buf.as_ptr() as *const libc::c_void, 1) };
        if result < 0 {
            return Err(Error::os_error().into());
        }
        Ok(())
    }
}
