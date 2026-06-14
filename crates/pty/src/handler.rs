use crate::PtyId;

/// Callback interface for PTY event notification.
pub trait PtyHandler {
    /// Invoked when data is read from the PTY primary.
    ///
    /// Returns `true` to continue reading, or `false` to apply backpressure
    /// and stop reading from this PTY for the current poll cycle.
    fn output(&mut self, id: PtyId, data: &[u8]) -> bool;

    /// Invoked when the PTY reaches EOF or exits.
    fn exit(&mut self, _id: PtyId) {}
}
