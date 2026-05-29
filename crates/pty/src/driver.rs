use std::{os::fd::RawFd, time::Duration};

use crate::{Interest, Result};

/// Abstraction for platform-specific asynchronous I/O drivers.
pub trait Driver {
    /// Registers a file descriptor with the driver for the specified interest.
    fn add(&mut self, fd: RawFd, interest: Interest) -> Result<()>;
    /// Deregisters a file descriptor from the driver.
    fn remove(&mut self, fd: RawFd) -> Result<()>;
    /// Polls for I/O events up to an optional timeout.
    fn poll(&mut self, timeout: Option<Duration>) -> Result<Vec<Event>>;
}

/// An I/O event produced by the driver.
pub struct Event {
    /// The file descriptor associated with the event.
    pub fd: RawFd,
    /// The readiness or completion interest triggered.
    pub interest: Interest,
}
