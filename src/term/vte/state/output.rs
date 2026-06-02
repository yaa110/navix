use crate::term::vte::types::PendingResponse;

/// Pending output to flush to the PTY master.
#[derive(Default)]
pub struct OutputState {
    pub pending_responses: Vec<PendingResponse>,
    pub bell_pending: bool,
}
