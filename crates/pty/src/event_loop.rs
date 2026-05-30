use std::{collections::VecDeque, io::Error as IoError, os::fd::RawFd, sync::Arc, time::Duration};

use rustc_hash::{FxHashMap, FxHashSet};

#[cfg(target_os = "linux")]
use crate::drivers::IoUringDriver;
use crate::{
    Driver, Error, Interest, PtyHandler, PtyId, PtyState, Result, Termination, device,
    drivers::MioDriver,
};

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

/// A buffered write payload with a write-offset cursor.
///
/// When a write to a PTY blocks (EAGAIN) or the write budget is reached,
/// the remaining data is enqueued as a `PendingWrite`. The `offset`
/// tracks how many bytes have already been written, avoiding re-copying
/// the buffer when `writev` makes partial progress.
struct PendingWrite {
    buf: Vec<u8>,
    offset: usize,
}

/// Core event loop managing PTY devices and asynchronous I/O operations.
pub struct EventLoop {
    config: Arc<EventLoopConfig>,
    driver: Box<dyn Driver + Send>,
    devices: BiVec<RawFd, PtyState>,
    ids: BiVec<RawFd, PtyId>,
    pending_writes: FxHashMap<RawFd, VecDeque<PendingWrite>>,
    pending_write_bytes: FxHashMap<RawFd, usize>,
    preempted_reads: FxHashSet<RawFd>,
    preempted_writes: FxHashSet<RawFd>,
    preempted_reads_work: FxHashSet<RawFd>,
    preempted_writes_work: FxHashSet<RawFd>,
    read_buf: Vec<u8>,
    child_pids_work: Vec<device::Pid>,
    next_id: u64,
    #[cfg(target_os = "linux")]
    pidfds: FxHashMap<RawFd, device::Pid>,
    child_pids: FxHashSet<device::Pid>,
}

/// Configuration options for the event loop.
pub struct EventLoopConfig {
    pub read_budget: usize,
    pub write_budget: usize,
    pub write_queue_limit: usize,
    pub max_events: usize,
    pub poll_timeout: Option<Duration>,
    pub pty_create_timeout: Duration,
}

impl Default for EventLoopConfig {
    fn default() -> Self {
        Self {
            read_budget: 64 * 1024,
            write_budget: 64 * 1024,
            write_queue_limit: 16 * 1024 * 1024,
            max_events: 1024,
            poll_timeout: Some(Duration::from_millis(1000)),
            pty_create_timeout: Duration::from_secs(10),
        }
    }
}

impl EventLoop {
    /// Creates a new event loop with the given configuration.
    pub fn new(config: Arc<EventLoopConfig>) -> Result<Self> {
        #[cfg(target_os = "linux")]
        let driver = IoUringDriver::new()
            .map(|d| Box::new(d) as Box<dyn Driver + Send>)
            .or_else(|_| MioDriver::new().map(|d| Box::new(d) as Box<dyn Driver + Send>))?;

        #[cfg(target_os = "macos")]
        let driver = Box::new(MioDriver::new()?);

        Ok(Self {
            config,
            driver,
            devices: BiVec::new(),
            ids: BiVec::new(),
            pending_writes: FxHashMap::with_capacity_and_hasher(16, Default::default()),
            pending_write_bytes: FxHashMap::with_capacity_and_hasher(16, Default::default()),
            preempted_reads: FxHashSet::with_capacity_and_hasher(16, Default::default()),
            preempted_writes: FxHashSet::with_capacity_and_hasher(16, Default::default()),
            preempted_reads_work: FxHashSet::with_capacity_and_hasher(16, Default::default()),
            preempted_writes_work: FxHashSet::with_capacity_and_hasher(16, Default::default()),
            read_buf: vec![0u8; 32 * 1024],
            child_pids_work: Vec::with_capacity(16),
            next_id: 0,
            #[cfg(target_os = "linux")]
            pidfds: FxHashMap::with_capacity_and_hasher(4, Default::default()),
            child_pids: FxHashSet::with_capacity_and_hasher(4, Default::default()),
        })
    }

    /// Spawns a new PTY process and registers it with the event loop.
    pub fn create_pty(
        &mut self,
        command: &str,
        args: &[&str],
        env: &[(&str, &str)],
        login: bool,
        cols: u16,
        rows: u16,
    ) -> Result<PtyId> {
        let state = device::forkpty(command, args, env, login, cols, rows)?;
        let id = PtyId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);

        self.driver.add(state.primary_fd, Interest::READ)?;
        self.ids.insert(state.primary_fd, id);
        self.devices.insert(state.primary_fd, state.clone());
        self.child_pids.insert(state.pid);

        // Edge-triggered poll mechanisms (kqueue on macOS, epoll on Linux) may
        // miss data written by the child process before the fd is registered.
        // Mark for immediate reading on the next poll to avoid losing it.
        self.preempted_reads.insert(state.primary_fd);

        #[cfg(target_os = "linux")]
        {
            let fd = unsafe {
                libc::syscall(libc::SYS_pidfd_open, state.pid as libc::pid_t, 0) as RawFd
            };
            if fd >= 0 {
                let _ = self.driver.add(fd, Interest::READ);
                self.pidfds.insert(fd, state.pid);
            }
        }

        Ok(id)
    }

    /// Returns the child PID for a given PTY, if it exists.
    pub fn pid(&self, pty_id: PtyId) -> Option<device::Pid> {
        let fd = self.ids.lookup(&pty_id).copied()?;
        self.devices.get(&fd).map(|s| s.pid)
    }

    /// Polls for I/O events and processes them, dispatching output and exit events to the handler.
    pub fn poll<H>(&mut self, handler: &mut H) -> Result<()>
    where
        H: PtyHandler,
    {
        let mut reads_work = std::mem::take(&mut self.preempted_reads_work);
        std::mem::swap(&mut self.preempted_reads, &mut reads_work);
        for fd in reads_work.drain() {
            let Some(id) = self.ids.get(&fd).copied() else {
                continue;
            };
            if !self.process_reads_until_eagain(fd, id, handler) {
                self.preempted_reads.insert(fd);
            }
        }
        self.preempted_reads_work = reads_work;

        let mut writes_work = std::mem::take(&mut self.preempted_writes_work);
        std::mem::swap(&mut self.preempted_writes, &mut writes_work);
        for fd in writes_work.drain() {
            if !self.flush_pending_writes(fd) {
                self.preempted_writes.insert(fd);
            }
        }
        self.preempted_writes_work = writes_work;

        for event in self.driver.poll(self.config.poll_timeout)? {
            let Some(id) = self.ids.get(&event.fd).copied() else {
                #[cfg(target_os = "linux")]
                if let Some(&pid) = self.pidfds.get(&event.fd) {
                    let mut status = 0i32;
                    let res = unsafe { libc::waitpid(pid as _, &mut status, libc::WNOHANG) };

                    if res > 0 {
                        self.child_pids.remove(&pid);
                        if let Some(fd) = self.devices.lookup(&(pid as libc::pid_t).into()).copied()
                        {
                            if let Some(id) = self.ids.get(&fd).copied() {
                                handler.exit(
                                    id,
                                    if libc::WIFEXITED(status) {
                                        Termination::Exit(libc::WEXITSTATUS(status))
                                    } else if libc::WIFSIGNALED(status) {
                                        Termination::Signal(libc::WTERMSIG(status))
                                    } else {
                                        Termination::Unknown
                                    },
                                );
                            }
                        }
                    } else if res < 0 {
                        let errno = IoError::last_os_error().raw_os_error().unwrap_or(0);
                        if errno == libc::EINTR {
                            continue;
                        }
                    }

                    if res != 0 {
                        let _ = self.driver.remove(event.fd);
                        let fd = event.fd;
                        self.pidfds.remove(&fd);
                        self.child_pids.remove(&pid);
                        unsafe {
                            libc::close(fd);
                        }
                    }
                }
                continue;
            };

            if event.interest.contains(Interest::WRITE) && !self.flush_pending_writes(event.fd) {
                self.preempted_writes.insert(event.fd);
            }

            if event.interest.contains(Interest::READ)
                && !self.process_reads_until_eagain(event.fd, id, handler)
            {
                self.preempted_reads.insert(event.fd);
            }
        }

        self.poll_child_exits(handler);

        Ok(())
    }

    fn process_reads_until_eagain<H>(&mut self, fd: RawFd, id: PtyId, handler: &mut H) -> bool
    where
        H: PtyHandler,
    {
        let mut total_read = 0usize;
        loop {
            let n = unsafe {
                libc::read(
                    fd,
                    self.read_buf.as_mut_ptr() as *mut libc::c_void,
                    self.read_buf.len(),
                )
            };
            if n == 0 {
                return false;
            }
            if n < 0 {
                let errno = IoError::last_os_error().raw_os_error().unwrap_or(0);
                if errno == libc::EINTR {
                    continue;
                }
                if errno == libc::EAGAIN || errno == libc::EWOULDBLOCK {
                    return true;
                }
                return false;
            }

            if !handler.output(id, &self.read_buf[..n as usize]) {
                return false;
            }
            total_read += n as usize;
            if total_read >= self.config.read_budget {
                return false;
            }
        }
    }

    /// Enqueues data to be written to the specified PTY.
    pub fn write(&mut self, id: PtyId, data: &[u8]) -> Result<usize> {
        let fd = self
            .ids
            .lookup(&id)
            .ok_or(Error::PtyNotFound(id))
            .copied()?;

        let mut written = 0usize;
        let mut total_written = 0usize;

        while written < data.len() {
            let n = unsafe { libc::write(fd, data[written..].as_ptr() as _, data.len() - written) };
            if n < 0 {
                let errno = IoError::last_os_error().raw_os_error().unwrap_or(0);
                if errno == libc::EINTR {
                    continue;
                }
                if errno == libc::EAGAIN || errno == libc::EWOULDBLOCK {
                    if !self.enqueue_pending_write(fd, data[written..].to_vec()) {
                        return Err(Error::Io(IoError::new(
                            std::io::ErrorKind::WouldBlock,
                            "write queue full",
                        )));
                    }
                    break;
                }
                return Err(Error::os_error());
            }
            if n == 0 {
                break;
            }
            written += n as usize;
            total_written += n as usize;
            if written >= self.config.write_budget {
                self.enqueue_pending_write(fd, data[written..].to_vec());
                break;
            }
        }
        Ok(total_written)
    }

    fn enqueue_pending_write(&mut self, fd: RawFd, data: Vec<u8>) -> bool {
        let current_bytes = self.pending_write_bytes.get(&fd).copied().unwrap_or(0);
        if current_bytes + data.len() > self.config.write_queue_limit {
            return false;
        }

        self.pending_write_bytes
            .insert(fd, current_bytes + data.len());
        self.pending_writes
            .entry(fd)
            .or_insert_with(|| {
                let _ = self.driver.add(fd, Interest::READ | Interest::WRITE);
                VecDeque::new()
            })
            .push_back(PendingWrite {
                buf: data,
                offset: 0,
            });

        true
    }

    fn flush_pending_writes(&mut self, fd: RawFd) -> bool {
        let Some(queue) = self.pending_writes.get_mut(&fd) else {
            return true;
        };

        if queue.is_empty() {
            self.pending_writes.remove(&fd);
            self.pending_write_bytes.remove(&fd);
            let _ = self.driver.add(fd, Interest::READ);
            return true;
        }

        let mut iovs = [libc::iovec {
            iov_base: std::ptr::null_mut(),
            iov_len: 0,
        }; 16];
        let iov_count = queue.len().min(16);
        for (i, pending) in queue.iter().take(iov_count).enumerate() {
            let remaining = pending.buf.len() - pending.offset;
            iovs[i] = libc::iovec {
                iov_base: unsafe { pending.buf.as_ptr().add(pending.offset) as *mut libc::c_void },
                iov_len: remaining,
            };
        }

        let n = unsafe { libc::writev(fd, iovs.as_ptr(), iov_count as i32) };
        if n < 0 {
            let errno = IoError::last_os_error().raw_os_error().unwrap_or(0);
            if errno == libc::EINTR {
                return false;
            }
            if errno == libc::EAGAIN || errno == libc::EWOULDBLOCK {
                return true;
            }
            return true;
        }

        let mut total_written = n as usize;
        let written_overall = total_written;

        if let Some(bytes) = self.pending_write_bytes.get_mut(&fd) {
            *bytes = bytes.saturating_sub(written_overall);
        }

        while let Some(pending) = queue.front_mut() {
            let remaining = pending.buf.len() - pending.offset;
            if total_written >= remaining {
                total_written -= remaining;
                queue.pop_front();
            } else {
                pending.offset += total_written;
                break;
            }
        }

        if queue.is_empty() {
            self.pending_writes.remove(&fd);
            let _ = self.driver.add(fd, Interest::READ);
            true
        } else {
            written_overall < self.config.write_budget
        }
    }

    /// Resizes the specified PTY.
    pub fn resize(&mut self, id: PtyId, cols: u16, rows: u16) -> Result<()> {
        let fd = self
            .ids
            .lookup(&id)
            .ok_or(Error::PtyNotFound(id))
            .copied()?;

        // On macOS, TIOCSWINSZ must be called on the secondary PTY, not the primary.
        // We use the stored secondary path to open it temporarily for resizing.
        #[cfg(target_os = "macos")]
        {
            let state = self.devices.get(&fd).ok_or(Error::PtyNotFound(id))?;
            let secondary_fd = unsafe {
                libc::open(
                    state.secondary_path.as_ptr(),
                    libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC,
                )
            };
            if secondary_fd < 0 {
                return Err(Error::os_error());
            }
            let result = device::set_winsize(secondary_fd, cols, rows);
            unsafe { libc::close(secondary_fd) };
            result?;
        }

        #[cfg(target_os = "linux")]
        {
            device::set_winsize(fd, cols, rows)?;
        }

        Ok(())
    }

    /// Closes the specified PTY and releases associated resources.
    ///
    /// Sends escalating signals to the child process group to ensure
    /// termination (SIGHUP → SIGTERM → SIGKILL), preventing hangs from
    /// commands like `yes` that may not respond to SIGHUP from the kernel.
    ///
    /// When `async_kill` is true, the signal escalation runs in a spawned
    /// thread so the caller is never blocked (used during shutdown).
    pub fn close(&mut self, pty_id: PtyId, async_kill: bool) -> Result<()> {
        let Some(fd) = self.ids.lookup(&pty_id).copied() else {
            return Ok(());
        };
        let res = self.driver.remove(fd);
        self.ids.remove(&fd);
        if let Some(state) = self.devices.remove(&fd) {
            if async_kill {
                let pid = state.pid;
                std::thread::spawn(move || Self::kill_process_group(pid));
            } else {
                Self::kill_process_group(state.pid);
            }
            self.child_pids.remove(&state.pid);
            #[cfg(target_os = "linux")]
            {
                if let Some((&pidfd_fd, _)) = self.pidfds.iter().find(|&(_, &p)| p == state.pid) {
                    let _ = self.driver.remove(pidfd_fd);
                    self.pidfds.remove(&pidfd_fd);
                    unsafe {
                        libc::close(pidfd_fd);
                    }
                }
            }
            unsafe {
                libc::close(state.primary_fd);
            }
        }
        self.pending_writes.remove(&fd);
        self.preempted_reads.remove(&fd);
        self.preempted_writes.remove(&fd);
        res
    }

    /// Kills a child process group: sends SIGHUP first (terminal gone),
    /// then SIGTERM if still alive, escalating to SIGKILL as last resort.
    /// All signals target the process group (`-pgid`) so that child
    /// processes of the shell (like `yes`) are also terminated.
    pub fn kill_process_group(pgid: device::Pid) {
        const HUP_WAIT_MS: u64 = 100;
        const TERM_WAIT_MS: u64 = 100;
        const KILL_WAIT_MS: u64 = 100;
        const POLL_INTERVAL_MS: u64 = 10;

        let neg_pgid = -(pgid as i32);

        if unsafe { libc::kill(neg_pgid, libc::SIGHUP) } != 0 {
            return;
        }
        if !Self::wait_group_dead(neg_pgid, HUP_WAIT_MS, POLL_INTERVAL_MS) {
            if unsafe { libc::kill(neg_pgid, libc::SIGTERM) } != 0 {
                return;
            }
            if !Self::wait_group_dead(neg_pgid, TERM_WAIT_MS, POLL_INTERVAL_MS) {
                if unsafe { libc::kill(neg_pgid, libc::SIGKILL) } != 0 {
                    return;
                }
                Self::wait_group_dead(neg_pgid, KILL_WAIT_MS, POLL_INTERVAL_MS);
            }
        }
    }

    /// Reaps all exited children in a process group and returns true when the
    /// group no longer exists (all processes died). Uses `kill(neg_pgid, 0)` to
    /// check for existence of the group without sending a signal.
    fn wait_group_dead(neg_pgid: i32, timeout_ms: u64, poll_interval_ms: u64) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
        loop {
            // Reap every exited child in the group (not just the first).
            loop {
                let mut status = 0i32;
                match unsafe { libc::waitpid(neg_pgid, &mut status, libc::WNOHANG) } {
                    -1 | 0 => break,
                    _ => continue,
                }
            }
            // Check whether the process group itself still exists.
            if unsafe { libc::kill(neg_pgid, 0) } != 0 {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(poll_interval_ms));
        }
        false
    }

    /// Registers an external file descriptor for read readiness monitoring.
    /// Events for this FD will be returned by [`poll`] but ignored by the
    /// [`EventLoop`] (the caller is responsible for draining and handling them).
    pub fn register(&mut self, fd: RawFd) -> Result<()> {
        self.driver.add(fd, Interest::READ)
    }

    /// Deregisters an external file descriptor previously registered with
    /// [`register`].
    pub fn deregister(&mut self, fd: RawFd) -> Result<()> {
        self.driver.remove(fd)
    }

    fn poll_child_exits<H: PtyHandler>(&mut self, handler: &mut H) {
        self.child_pids_work.clear();
        self.child_pids_work.extend(self.child_pids.iter());
        let mut pids = std::mem::take(&mut self.child_pids_work);
        for pid in pids.drain(..) {
            // On Linux, PIDs with active pidfds are notified via driver events
            // and should not be polled here to avoid redundant syscalls.
            #[cfg(target_os = "linux")]
            {
                if self.pidfds.values().any(|&p| p == pid) {
                    continue;
                }
            }

            let mut status = 0i32;
            match unsafe { libc::waitpid(pid as _, &mut status, libc::WNOHANG) } {
                0 => {},
                -1 => {
                    self.child_pids.remove(&pid);
                },
                _ => {
                    self.child_pids.remove(&pid);
                    if let Some(fd) = self.devices.lookup(&(pid as libc::pid_t).into()).copied() {
                        if let Some(id) = self.ids.get(&fd).copied() {
                            let _ = self.process_reads_until_eagain(fd, id, handler);
                            handler.exit(
                                id,
                                if libc::WIFEXITED(status) {
                                    Termination::Exit(libc::WEXITSTATUS(status))
                                } else if libc::WIFSIGNALED(status) {
                                    Termination::Signal(libc::WTERMSIG(status))
                                } else {
                                    Termination::Unknown
                                },
                            );
                        }
                    }
                },
            }
        }
        self.child_pids_work = pids;
    }
}
