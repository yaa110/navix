use std::{os::fd::RawFd, time::Duration};

use io_uring::{
    IoUring,
    opcode::{AsyncCancel, PollAdd, Timeout},
    types::{Fd, Timespec},
};
use rustc_hash::FxHashMap;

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

/// Sentinel user_data for completions we want to ignore (cancellations,
/// timer expirations from an older API). Real registrations never reach
/// this value because `next_token` would have to wrap u64.
const IGNORED_TOKEN: u64 = u64::MAX;
const RING_DEPTH: u32 = 1024;

pub struct IoUringDriver {
    ring: IoUring,
    registered: BiVec<RawFd, u64>,
    interests: FxHashMap<RawFd, Interest>,
    next_token: u64,
    completed_entries: Vec<(u64, i32, u32)>,
}

impl IoUringDriver {
    pub fn new() -> Result<Self> {
        Ok(Self {
            ring: IoUring::new(RING_DEPTH)?,
            registered: BiVec::new(),
            interests: FxHashMap::with_capacity_and_hasher(16, Default::default()),
            next_token: 0,
            completed_entries: Vec::new(),
        })
    }

    /// Submits a one-shot `PollAdd` for `fd`. We deliberately do NOT use
    /// `multi(true)` here: multi-shot polls require kernel ≥ 5.13 and have
    /// had silent re-arm bugs in various intermediate versions. If the
    /// wake fd's multi-shot ever drops without setting `F_MORE = false`,
    /// every subsequent `notify()` is lost and the worker deadlocks until
    /// the configured poll timeout. One-shot + manual re-arm matches what
    /// mio's epoll backend does on Linux and never loses a wake-up.
    fn submit_poll_add(&mut self, fd: RawFd, token: u64, interest: Interest) -> Result<()> {
        let mask = if interest.contains(Interest::WRITE) {
            libc::POLLIN | libc::POLLOUT
        } else {
            libc::POLLIN
        };
        let entry = PollAdd::new(Fd(fd), mask as _).build().user_data(token);
        unsafe {
            self.ring.submission().push(&entry)?;
        }
        Ok(())
    }
}

impl Driver for IoUringDriver {
    fn add(&mut self, fd: RawFd, interest: Interest) -> Result<()> {
        let token = if let Some(&old_token) = self.registered.get(&fd) {
            // Cancel old poll request. The old token will eventually come back as ECANCELED.
            let cancel_entry = AsyncCancel::new(old_token).build().user_data(IGNORED_TOKEN);
            unsafe {
                if self.ring.submission().push(&cancel_entry).is_err() {
                    self.ring.submit()?;
                    let _ = self.ring.submission().push(&cancel_entry);
                }
            }

            let token = self.next_token;
            self.next_token = self.next_token.wrapping_add(1);
            self.registered.remove(&fd);
            self.registered.insert(fd, token);
            token
        } else {
            let token = self.next_token;
            self.next_token = self.next_token.wrapping_add(1);
            self.registered.insert(fd, token);
            token
        };

        if self.submit_poll_add(fd, token, interest).is_err() {
            self.ring.submit()?;
            self.submit_poll_add(fd, token, interest)?;
        }
        self.interests.insert(fd, interest);
        Ok(())
    }

    fn remove(&mut self, fd: RawFd) -> Result<()> {
        if let Some(token) = self.registered.remove(&fd) {
            let entry = AsyncCancel::new(token).build().user_data(IGNORED_TOKEN);
            unsafe {
                if self.ring.submission().push(&entry).is_err() {
                    self.ring.submit()?;
                    let _ = self.ring.submission().push(&entry);
                }
            }
            self.ring.submit()?;
        }
        self.interests.remove(&fd);
        Ok(())
    }

    fn poll(&mut self, timeout: Option<Duration>) -> Result<Vec<Event>> {
        // For bounded waits we submit a Timeout SQE that is auto-cleared by
        // io_uring once the wait completes (count = 1, no IORING_TIMEOUT_*
        // flags). This avoids `submit_with_args` (needs kernel ≥ 5.11) and
        // avoids the multi-call CQE-accumulation problem the original code
        // had: the Timeout op cancels itself the first time _any_ CQE
        // satisfies the wait, including the timer firing.
        // Keep `ts` alive until after `submit_and_wait` returns; `Timeout::new`
        // stores a raw pointer to `ts` in the SQE.
        let ts_storage: Option<Timespec> = timeout.filter(|d| !d.is_zero()).map(Into::into);
        if let Some(ref ts) = ts_storage {
            let entry = Timeout::new(ts).count(1).build().user_data(IGNORED_TOKEN);
            unsafe {
                if self.ring.submission().push(&entry).is_err() {
                    self.ring.submit()?;
                    let _ = self.ring.submission().push(&entry);
                }
            }
        }

        let wait_for = match timeout {
            Some(d) if d.is_zero() => 0,
            _ => 1,
        };

        // submit_and_wait(0) submits without waiting; submit_and_wait(n>0)
        // submits then waits for `n` CQEs (or the Timeout SQE to expire).
        self.ring.submit_and_wait(wait_for)?;

        self.completed_entries.clear();
        {
            let mut cq = self.ring.completion();
            cq.sync();
            for entry in cq {
                self.completed_entries
                    .push((entry.user_data(), entry.result(), entry.flags()));
            }
        }

        let mut events = Vec::with_capacity(self.completed_entries.len());
        let entries: Vec<(u64, i32, u32)> = self.completed_entries.drain(..).collect();
        for &(token, result, _flags) in &entries {
            if token == IGNORED_TOKEN {
                // Timer expirations, cancel completions, and old POLL_ADDs
                // canceled by `add()`/`remove()` all funnel here.
                continue;
            }

            // If this token is no longer the "current" one for any FD, ignore it.
            // This safely handles completions from canceled requests.
            let Some(fd) = self.registered.lookup(&token).copied() else {
                continue;
            };

            let interest = self.interests.get(&fd).copied().unwrap_or(Interest::READ);

            if result < 0 {
                // Fatal fd errors (e.g. EBADF) must not re-arm or we spin forever.
                if result == -libc::ECANCELED {
                    if self.submit_poll_add(fd, token, interest).is_err() {
                        self.ring.submit()?;
                        let _ = self.submit_poll_add(fd, token, interest);
                    }
                }
                continue;
            }

            // One-shot PollAdd fires exactly once then disarms — re-arm now
            // so the next edge produces a CQE.
            if self.submit_poll_add(fd, token, interest).is_err() {
                self.ring.submit()?;
                let _ = self.submit_poll_add(fd, token, interest);
            }

            let is_read = (result & (libc::POLLIN | libc::POLLERR | libc::POLLHUP) as i32) != 0;
            let is_write = (result & libc::POLLOUT as i32) != 0;

            let ev_interest = if is_read && is_write {
                Interest::READ | Interest::WRITE
            } else if is_write {
                Interest::WRITE
            } else if is_read {
                Interest::READ
            } else {
                continue;
            };

            events.push(Event {
                fd,
                interest: ev_interest,
            });
        }

        Ok(events)
    }
}
