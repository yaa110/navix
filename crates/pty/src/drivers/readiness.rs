use std::{os::fd::RawFd, time::Duration};

use mio::{Events, Poll, Token, unix::SourceFd};

use crate::{Driver, Event, Interest, Result, collections::BiHashMap};

pub struct MioDriver {
    poller: Poll,
    events: Events,
    registered: BiHashMap<RawFd, usize>,
    next_token: usize,
}

impl MioDriver {
    pub fn new() -> Result<Self> {
        Ok(Self {
            poller: Poll::new()?,
            events: Events::with_capacity(1024),
            registered: BiHashMap::new(),
            next_token: 0,
        })
    }
}

impl Driver for MioDriver {
    fn add(&mut self, fd: RawFd, interest: Interest) -> Result<()> {
        let mut src = SourceFd(&fd);

        let mio_interest = if interest.contains(Interest::WRITE) {
            mio::Interest::READABLE | mio::Interest::WRITABLE
        } else {
            mio::Interest::READABLE
        };

        if let Some(&token) = self.registered.get(&fd) {
            self.poller
                .registry()
                .reregister(&mut src, Token(token), mio_interest)?;
        } else {
            let token = self.next_token;
            self.next_token = self.next_token.wrapping_add(1);
            self.poller
                .registry()
                .register(&mut src, Token(token), mio_interest)?;
            self.registered.insert(fd, token);
        }
        Ok(())
    }

    fn remove(&mut self, fd: RawFd) -> Result<()> {
        let mut src = SourceFd(&fd);
        self.poller.registry().deregister(&mut src)?;
        self.registered.remove(&fd);
        Ok(())
    }

    fn poll(&mut self, timeout: Option<Duration>) -> Result<Vec<Event>> {
        self.poller.poll(&mut self.events, timeout)?;
        Ok(self
            .events
            .iter()
            .filter_map(|event| {
                Some(Event {
                    fd: self.registered.lookup(&event.token().0).copied()?,
                    interest: if event.is_writable() {
                        Interest::WRITE
                    } else {
                        Interest::READ
                    },
                })
            })
            .collect())
    }
}
