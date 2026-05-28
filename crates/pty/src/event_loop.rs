#[cfg(target_os = "linux")]
use crate::drivers::IoUringDriver;
use crate::drivers::MioDriver;
use crate::{
    Driver, Error, Interest, PtyHandler, PtyId, PtyState, Result, Termination,
    collections::BiHashMap, device,
};
use std::sync::Arc;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::Error as IoError,
    mem::zeroed,
    os::fd::RawFd,
    time::Duration,
};

/// Core event loop managing PTY devices and asynchronous I/O operations.
pub struct EventLoop {
    config: Arc<EventLoopConfig>,
    driver: Box<dyn Driver + Send>,
    devices: BiHashMap<RawFd, PtyState>,
    ids: BiHashMap<RawFd, PtyId>,
    pending_writes: HashMap<RawFd, VecDeque<Vec<u8>>>,
    pending_write_bytes: HashMap<RawFd, usize>,
    preempted_reads: HashSet<RawFd>,
    preempted_writes: HashSet<RawFd>,
    next_id: u64,
    #[cfg(target_os = "linux")]
    pidfds: HashMap<RawFd, device::Pid>,
}

/// Configuration options for the event loop.
pub struct EventLoopConfig {
    pub read_budget: usize,
    pub write_budget: usize,
    pub write_queue_limit: usize,
    pub max_events: usize,
    pub poll_timeout: Option<Duration>,
}

impl Default for EventLoopConfig {
    fn default() -> Self {
        Self {
            read_budget: 64 * 1024,
            write_budget: 64 * 1024,
            write_queue_limit: 16 * 1024 * 1024,
            max_events: 1024,
            poll_timeout: Some(Duration::from_millis(100)),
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
            devices: BiHashMap::new(),
            ids: BiHashMap::new(),
            pending_writes: HashMap::new(),
            pending_write_bytes: HashMap::new(),
            preempted_reads: HashSet::new(),
            preempted_writes: HashSet::new(),
            next_id: 0,
            #[cfg(target_os = "linux")]
            pidfds: HashMap::new(),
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

        // Edge-triggered poll mechanisms (kqueue on macOS, epoll on Linux) may
        // miss data written by the child process before the fd is registered.
        // Mark for immediate reading on the next poll to avoid losing it.
        self.preempted_reads.insert(state.primary_fd);

        #[cfg(target_os = "linux")]
        {
            let pidfd = unsafe {
                libc::syscall(libc::SYS_pidfd_open, state.pid as libc::pid_t, 0) as RawFd
            };
            if pidfd >= 0 {
                let _ = self.driver.add(pidfd, Interest::READ);
                self.pidfds.insert(pidfd, state.pid);
            }
        }

        Ok(id)
    }

    /// Polls for I/O events and processes them, dispatching output and exit events to the handler.
    pub fn poll<H>(&mut self, handler: &mut H) -> Result<()>
    where
        H: PtyHandler,
    {
        let preempted_read_fds: Vec<RawFd> = self.preempted_reads.drain().collect();
        for fd in preempted_read_fds {
            let Some(id) = self.ids.get(&fd).copied() else {
                continue;
            };
            if !self.process_reads_until_eagain(fd, id, handler) {
                self.preempted_reads.insert(fd);
            }
        }

        let preempted_write_fds: Vec<RawFd> = self.preempted_writes.drain().collect();
        for fd in preempted_write_fds {
            if !self.flush_pending_writes(fd) {
                self.preempted_writes.insert(fd);
            }
        }

        for event in self.driver.poll(self.config.poll_timeout)? {
            let Some(id) = self.ids.get(&event.fd).copied() else {
                #[cfg(target_os = "linux")]
                if let Some(&pid) = self.pidfds.get(&event.fd) {
                    let mut status = 0i32;
                    let res = unsafe { libc::waitpid(pid as _, &mut status, libc::WNOHANG) };

                    if res > 0 {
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

        #[cfg(target_os = "linux")]
        if self.pidfds.is_empty() && self.devices.len() != 0 {
            self.wait_children(handler);
        }

        #[cfg(target_os = "macos")]
        self.wait_children(handler);

        Ok(())
    }

    fn process_reads_until_eagain<H>(&mut self, fd: RawFd, id: PtyId, handler: &mut H) -> bool
    where
        H: PtyHandler,
    {
        let mut total_read = 0usize;
        let mut bufs: [[u8; 4096]; 8] = [[0u8; 4096]; 8];
        let mut iovs: [libc::iovec; 8] = unsafe { zeroed() };

        for i in 0..8 {
            iovs[i] = libc::iovec {
                iov_base: bufs[i].as_mut_ptr() as *mut libc::c_void,
                iov_len: bufs[i].len(),
            };
        }

        loop {
            let n = unsafe { libc::readv(fd, iovs.as_ptr(), 8) };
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

            let mut remaining = n as usize;
            for buf in &bufs {
                if remaining == 0 {
                    break;
                }
                let len = remaining.min(buf.len());
                handler.output(id, &buf[..len]);
                remaining -= len;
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
            .push_back(data);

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

        let iov_count = queue.len().min(1024);
        let mut iovs: Vec<libc::iovec> = Vec::with_capacity(iov_count);
        for data in queue.iter().take(iov_count) {
            iovs.push(libc::iovec {
                iov_base: data.as_ptr() as *mut libc::c_void,
                iov_len: data.len(),
            });
        }

        let n = unsafe { libc::writev(fd, iovs.as_ptr(), iovs.len() as i32) };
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

        while let Some(data) = queue.front_mut() {
            if total_written >= data.len() {
                total_written -= data.len();
                queue.pop_front();
            } else {
                let remaining = data[total_written..].to_vec();
                data.clear();
                data.extend_from_slice(&remaining);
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
    pub fn close(&mut self, pty_id: PtyId) -> Result<()> {
        let Some(fd) = self.ids.lookup(&pty_id).copied() else {
            return Ok(());
        };
        let res = self.driver.remove(fd);
        self.ids.remove(&fd);
        self.devices
            .remove(&fd)
            .map(|state| unsafe { libc::close(state.primary_fd) });
        self.pending_writes.remove(&fd);
        self.preempted_reads.remove(&fd);
        self.preempted_writes.remove(&fd);
        res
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

    fn wait_children<H: PtyHandler>(&mut self, handler: &mut H) {
        let mut status = 0i32;
        while let pid @ 1.. = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) } {
            let Some(fd) = self.devices.lookup(&pid.into()).copied() else {
                continue;
            };
            let Some(id) = self.ids.get(&fd).copied() else {
                continue;
            };

            // Drain any remaining data from the PTY before reporting exit.
            // On macOS, if the secondary closes before data is read, the data
            // may be lost, so we must read it first.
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
}
