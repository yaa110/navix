use std::time::Duration;

/// Configuration options for the event loop.
pub struct EventLoopConfig {
    /// Max bytes a single `read_fd` call will pull from one PTY before
    /// preempting. Caps memory churn from a single chatty pty.
    pub read_budget: usize,
    /// Max wall-clock time a single `read_fd` call may spend before
    /// preempting. This is the dominant fairness lever: it bounds the
    /// worst-case event-loop iteration time regardless of how slow the
    /// VTE handler is, which in turn bounds shutdown latency. Roughly
    /// `read_time_budget * active_pty_count` is the cap on how long the
    /// worker can take to notice `should_exit`.
    pub read_time_budget: Duration,
    pub write_budget: usize,
    pub backpressure_limit: usize,
    pub max_events: usize,
    /// Max blocking time for `driver.poll()` when there is no pending
    /// preempted work. When work IS pending, the event loop polls with
    /// a zero timeout regardless of this setting.
    pub poll_timeout: Option<Duration>,
    pub pty_create_timeout: Duration,
}

impl Default for EventLoopConfig {
    fn default() -> Self {
        Self {
            read_budget: 256 * 1024,
            read_time_budget: Duration::from_millis(2),
            write_budget: 64 * 1024,
            backpressure_limit: 16 * 1024 * 1024,
            max_events: 1024,
            poll_timeout: Some(Duration::from_millis(250)),
            pty_create_timeout: Duration::from_secs(10),
        }
    }
}
