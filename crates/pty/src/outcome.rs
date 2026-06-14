/// Outcome of draining readable data from an fd.
#[derive(PartialEq, Eq)]
pub enum ReadOutcome {
    /// No more data available — wait for the next driver event.
    Idle,
    /// EOF, read error, or handler backpressure — stop processing this fd.
    Done,
    /// Per-call read or time budget reached but more data may be
    /// available — schedule via [`PreemptSet`] and retry next cycle.
    Preempted,
}

/// Outcome of flushing the write queue for an fd.
#[derive(PartialEq, Eq)]
pub enum FlushOutcome {
    /// Queue is empty — no more work.
    Done,
    /// Write would block — wait for driver to signal writability.
    Waiting,
    /// Budget exhausted or interrupted — retry next cycle via preemption.
    Pending,
}
