use crate::{Interest, Result};
use std::{os::fd::RawFd, time::Duration};

pub trait Driver {
    fn add(&mut self, fd: RawFd, interest: Interest) -> Result<()>;
    fn remove(&mut self, fd: RawFd) -> Result<()>;
    fn poll(&mut self, timeout: Option<Duration>) -> Result<Vec<Event>>;
}

pub struct Event {
    pub fd: RawFd,
    pub interest: Interest,
}
