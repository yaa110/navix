use crate::PtyId;

/// Callback interface for PTY event notification.
pub trait PtyHandler {
    /// Invoked when data is read from the PTY primary.
    fn output(&mut self, id: PtyId, data: &[u8]);

    /// Invoked when the child process associated with the PTY exits.
    ///
    /// The terminal emulator must explicitly call `EventLoop::close(pty_id)`
    /// to release associated resources.
    fn exit(&mut self, id: PtyId, termination: Termination);
}

/// Describes how a PTY child process terminated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Termination {
    /// Process exited gracefully with a status code.
    Exit(i32),
    /// Process was terminated by a signal.
    Signal(i32),
    /// Process termination reason is unknown.
    Unknown,
}
