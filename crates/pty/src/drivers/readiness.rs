use std::{os::fd::RawFd, time::Duration};

use mio::{Events, Poll, Token, unix::SourceFd};

use crate::{Driver, Event, Interest, Result};

struct BiVec<K, V>(Vec<(K, V)>);

impl<K: Eq, V: Eq> BiVec<K, V> {
    fn new() -> Self {
        Self(Vec::new())
    }
    fn get(&self, k: &K) -> Option<&V> {
        self.0.iter().find(|(key, _)| key == k).map(|(_, v)| v)
    }
    fn lookup(&self, v: &V) -> Option<&K> {
        self.0.iter().find(|(_, val)| val == v).map(|(k, _)| k)
    }
    fn insert(&mut self, k: K, v: V) {
        self.0.retain(|(ek, ev)| ek != &k && ev != &v);
        self.0.push((k, v));
    }
    fn remove(&mut self, k: &K) -> Option<V> {
        self.0
            .iter()
            .position(|(key, _)| key == k)
            .map(|i| self.0.swap_remove(i).1)
    }
}

pub struct MioDriver {
    poller: Poll,
    events: Events,
    registered: BiVec<RawFd, usize>,
    next_token: usize,
}

impl MioDriver {
    pub fn new() -> Result<Self> {
        Ok(Self {
            poller: Poll::new()?,
            events: Events::with_capacity(1024),
            registered: BiVec::new(),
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
        let mut res = Vec::with_capacity(self.events.iter().count());
        for event in self.events.iter() {
            if let Some(&fd) = self.registered.lookup(&event.token().0) {
                let mut interest = None;
                if event.is_readable() || event.is_read_closed() {
                    interest = Some(Interest::READ);
                }
                if event.is_writable() || event.is_write_closed() {
                    interest = match interest {
                        Some(i) => Some(i | Interest::WRITE),
                        None => Some(Interest::WRITE),
                    };
                }
                if let Some(interest) = interest {
                    res.push(Event { fd, interest });
                }
            }
        }
        Ok(res)
    }
}
