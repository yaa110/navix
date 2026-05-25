use crate::PtyId;

pub trait PtyHandler {
    /// Called when data is read from the PTY master.
    fn output(&mut self, id: PtyId, data: &[u8]);

    /// Called when the child process associated with the PTY exits.
    ///
    /// The PTY is **not** automatically closed when the child process exits. This allows
    /// the terminal emulator to finish reading any buffered output, display an exit
    /// status message (e.g., "Process exited with code 0"), or wait for a user action
    /// before closing the tab.
    ///
    /// The terminal emulator **must** explicitly call `EventLoop::close(pty_id)`
    /// when it is ready to release the OS resources and file descriptors associated
    /// with this PTY.
    fn exit(&mut self, id: PtyId, termination: Termination);
}

pub enum Termination {
    Exit(i32),
    Signal(i32),
    Unknown,
}
