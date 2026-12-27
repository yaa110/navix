use std::{
    io,
    io::Error as IoError,
    os::fd::RawFd,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
use libc::O_CLOEXEC;
#[cfg(target_os = "macos")]
use libc::O_NOCTTY;
#[cfg(target_os = "macos")]
use libc::O_RDWR;
use libc::{EAGAIN, EINTR, EWOULDBLOCK, c_void, iovec};
use rustc_hash::{FxHashMap, FxHashSet};

#[cfg(target_os = "linux")]
use crate::drivers::IoUringDriver;
use crate::{
    Driver, Error, Interest, Pid, PtyHandler, PtyId, PtyState, Reaper, Result, bivec::BiVec,
    device, drivers::MioDriver, preempt::PreemptSet, ring_queue::RingQueue,
};

/// Core event loop managing PTY devices and asynchronous I/O operations.
pub struct EventLoop {
    config: Arc<EventLoopConfig>,
    driver: Box<dyn Driver + Send>,
    reaper: Arc<Reaper>,
    next_id: Arc<AtomicU64>,
    devices: BiVec<RawFd, PtyState>,
    pty_ids: BiVec<RawFd, PtyId>,
    write_queues: FxHashMap<RawFd, RingQueue>,
    eof_fds: FxHashSet<RawFd>,
    preempted_reads: PreemptSet<RawFd>,
    preempted_writes: PreemptSet<RawFd>,
    read_buf: Vec<u8>,
    /// Optional waker fd used by the worker to interrupt `poll()` from
    /// another thread. Tracked separately so we can drain it after every
    /// poll cycle (required for edge-triggered drivers like mio).
    waker_fd: Option<RawFd>,
    pub poll_timeout_override: Option<Option<Duration>>,
}

use crate::{
    config::EventLoopConfig,
    outcome::{FlushOutcome, ReadOutcome},
};

impl EventLoop {
    /// Creates a new event loop with the given configuration.
    ///
    /// `next_id` is a shared atomic counter used to assign globally unique
    /// [`PtyId`]s across all event loops backed by the same [`Reaper`].
    /// Two event loops MUST share the same counter, otherwise their PTY
    /// ids will collide in the reaper's tracking map and a close in one
    /// loop can mistakenly tear down a PTY owned by the other.
    pub fn new(
        config: Arc<EventLoopConfig>,
        reaper: Arc<Reaper>,
        next_id: Arc<AtomicU64>,
    ) -> Result<Self> {
        #[cfg(target_os = "linux")]
        let driver = IoUringDriver::new()
            .map(|d| Box::new(d) as Box<dyn Driver + Send>)
            .or_else(|_| MioDriver::new().map(|d| Box::new(d) as Box<dyn Driver + Send>))?;

        #[cfg(target_os = "macos")]
        let driver = Box::new(MioDriver::new()?);

        Ok(Self {
            config,
            driver,
            reaper,
            next_id,
            devices: BiVec::new(),
            pty_ids: BiVec::new(),
            write_queues: FxHashMap::with_capacity_and_hasher(16, Default::default()),
            eof_fds: FxHashSet::with_capacity_and_hasher(16, Default::default()),
            preempted_reads: PreemptSet::with_capacity(16),
            preempted_writes: PreemptSet::with_capacity(16),
            // Kept deliberately small. A `read()` returns at most this many
            // bytes, and `handler.output` is called once per syscall — so this
            // is also the upper bound on the data a single (potentially slow)
            // handler call has to process. With this cap, worst-case
            // read_fd iteration time is `handler_cost_per_8KB` rather than
            // `handler_cost_per_64KB`, which matters on Linux where the PTY
            // kernel buffer can hand us tens of KB per syscall.
            read_buf: vec![0u8; 64 * 1024],
            waker_fd: None,
            poll_timeout_override: None,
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
        self.create_pty_in_dir(command, args, env, login, cols, rows, 0, 0, None)
    }

    /// Spawns a new PTY process in the optional working directory `cwd` with
    /// pixel dimensions `(xpixel, ypixel)` and registers it with the event loop.
    #[allow(clippy::too_many_arguments)]
    pub fn create_pty_in_dir(
        &mut self,
        command: &str,
        args: &[&str],
        env: &[(&str, &str)],
        login: bool,
        cols: u16,
        rows: u16,
        xpixel: u16,
        ypixel: u16,
        cwd: Option<&str>,
    ) -> Result<PtyId> {
        let state = device::forkpty(command, args, env, login, cols, rows, xpixel, ypixel, cwd)?;
        let fd = state.primary_fd;
        let id = PtyId(self.next_id.fetch_add(1, Ordering::Relaxed));

        // Track the child with the reaper BEFORE registering with the driver,
        // so that if the child exits very early the reaper sees the entry
        // and removes it on waitpid.
        self.reaper.insert(id, state.pid);

        if let Err(err) = self.driver.add(fd, Interest::READ) {
            // Roll back: kill the child and close the fd we just opened.
            self.reaper.kill(id);
            unsafe { libc::close(fd) };
            return Err(err);
        }

        self.pty_ids.insert(fd, id);
        self.devices.insert(fd, state);

        // Edge-triggered poll mechanisms (kqueue on macOS, epoll on Linux) may
        // miss data written by the child process before the fd is registered.
        // Mark for immediate reading on the next poll to avoid losing it.
        self.preempted_reads.mark(fd);

        Ok(id)
    }

    /// Registers a file descriptor used to wake `poll()` from another
    /// thread (typically a pipe/eventfd). The event loop reads any pending
    /// bytes after every poll cycle so subsequent writes always generate a
    /// fresh edge — required for edge-triggered drivers like mio.
    /// Returns the PTY master fd and child shell pid for `pty_id`.
    ///
    /// Used by the embedding terminal to classify the pane as busy on demand
    /// (foreground process group lookup) without extra polling on the hot path.
    pub fn pty_process(&self, pty_id: PtyId) -> Option<(RawFd, Pid)> {
        let fd = self.pty_ids.lookup(&pty_id).copied()?;
        let state = self.devices.get(&fd)?;
        Some((fd, state.pid))
    }

    pub fn set_waker(&mut self, fd: RawFd) -> Result<()> {
        self.waker_fd = Some(fd);
        self.driver.add(fd, Interest::READ)
    }

    /// Polls for I/O events and processes them, dispatching output and exit events to the handler.
    ///
    /// If any fd was preempted (more work pending after the per-call read
    /// or time budget), the driver poll runs with a zero timeout — we
    /// already have work to do and waiting for a fresh edge that
    /// edge-triggered drivers will not emit while the kernel buffer
    /// stays non-empty would just stall the worker.
    pub fn poll<H>(&mut self, handler: &mut H) -> Result<()>
    where
        H: PtyHandler,
    {
        self.drain_preempted_reads(handler);
        self.drain_preempted_writes();

        let timeout = if !self.preempted_reads.is_empty() || !self.preempted_writes.is_empty() {
            Some(Duration::ZERO)
        } else if let Some(over) = self.poll_timeout_override {
            over
        } else {
            self.config.poll_timeout
        };

        let result = self.process_driver_events(timeout, handler);
        self.drain_waker();
        result
    }

    fn drain_preempted_reads<H>(&mut self, handler: &mut H)
    where
        H: PtyHandler,
    {
        for fd in self.preempted_reads.drain() {
            // The fd may have been removed by `close` since the mark was set.
            let Some(id) = self.pty_ids.get(&fd).copied() else {
                continue;
            };
            if self.read_fd(fd, id, handler) == ReadOutcome::Preempted {
                self.preempted_reads.mark(fd);
            }
        }
    }

    fn drain_preempted_writes(&mut self) {
        for fd in self.preempted_writes.drain() {
            if self.flush_write_queue(fd) == FlushOutcome::Pending {
                self.preempted_writes.mark(fd);
            }
        }
    }

    fn process_driver_events<H>(&mut self, timeout: Option<Duration>, handler: &mut H) -> Result<()>
    where
        H: PtyHandler,
    {
        for event in self.driver.poll(timeout)? {
            // Ignore events for the waker fd — `drain_waker` consumes any
            // bytes after the poll. Without this skip, a waker event would
            // fall through into the `pty_ids` lookup and be silently dropped,
            // which is correct but wastes the lookup.
            if Some(event.fd) == self.waker_fd {
                continue;
            }

            let Some(id) = self.pty_ids.get(&event.fd).copied() else {
                continue;
            };

            if event.interest.contains(Interest::WRITE)
                && self.flush_write_queue(event.fd) == FlushOutcome::Pending
            {
                self.preempted_writes.mark(event.fd);
            }

            if event.interest.contains(Interest::READ) && !self.eof_fds.contains(&event.fd) {
                match self.read_fd(event.fd, id, handler) {
                    ReadOutcome::Preempted => self.preempted_reads.mark(event.fd),
                    ReadOutcome::Done | ReadOutcome::Idle => {},
                }
            }
        }
        Ok(())
    }

    /// Drains any pending bytes from the waker fd so the next external
    /// `notify()` produces a fresh edge that wakes `poll()`.
    fn drain_waker(&self) {
        let Some(fd) = self.waker_fd else {
            return;
        };
        let mut buf = [0u8; 64];
        loop {
            let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut c_void, buf.len()) };
            if n <= 0 {
                let errno = IoError::last_os_error().raw_os_error().unwrap_or(0);
                if errno == EINTR {
                    continue;
                }
                break;
            }
        }
    }

    /// Enqueues data to be written to the specified PTY.
    ///
    /// Preserves byte-stream order: if a write queue already exists for this
    /// fd (because an earlier write was partial / EAGAIN'd), `data` is
    /// appended to the back of that queue rather than being sent to the
    /// kernel directly. Without this, a kernel-side EAGAIN on a large write
    /// (e.g. the shell integration script we send at PTY creation, which
    /// easily exceeds the slave's input buffer) would leave a tail in the
    /// queue, and the very next call (a user keystroke) could slip in front
    /// of that tail via a successful `libc::write` — the shell would then
    /// see the keystroke spliced into the middle of its own startup script,
    /// breaking prompt setup and silently swallowing subsequent input.
    pub fn write(&mut self, id: PtyId, data: &[u8]) -> Result<usize> {
        let fd = self
            .pty_ids
            .lookup(&id)
            .ok_or(Error::PtyNotFound(id))
            .copied()?;

        if self.write_queues.contains_key(&fd) {
            if !self.enqueue_write(fd, data) {
                return Err(Error::Io(IoError::new(
                    io::ErrorKind::WouldBlock,
                    "write queue full",
                )));
            }
            return Ok(data.len());
        }

        let mut written = 0usize;

        while written < data.len() {
            let n = unsafe { libc::write(fd, data[written..].as_ptr() as _, data.len() - written) };
            if n < 0 {
                let errno = IoError::last_os_error().raw_os_error().unwrap_or(0);
                if errno == EINTR {
                    continue;
                }
                if errno == EAGAIN || errno == EWOULDBLOCK {
                    if !self.enqueue_write(fd, &data[written..]) {
                        return Err(Error::Io(IoError::new(
                            io::ErrorKind::WouldBlock,
                            "write queue full",
                        )));
                    }
                    // The unwritten tail has been accepted into the queue;
                    // tell the caller all of `data` is acknowledged so it
                    // doesn't retry and re-queue the same bytes.
                    written = data.len();
                    break;
                }
                return Err(Error::os_error());
            }
            if n == 0 {
                break;
            }
            written += n as usize;
            if written < data.len() && written >= self.config.write_budget {
                if self.enqueue_write(fd, &data[written..]) {
                    written = data.len();
                }
                break;
            }
        }
        Ok(written)
    }

    /// Resizes the specified PTY.
    pub fn resize(&mut self, id: PtyId, cols: u16, rows: u16) -> Result<()> {
        self.resize_with_pixels(id, cols, rows, 0, 0)
    }

    /// Resizes the specified PTY, reporting pixel dimensions via `TIOCSWINSZ`.
    pub fn resize_with_pixels(
        &mut self,
        id: PtyId,
        cols: u16,
        rows: u16,
        xpixel: u16,
        ypixel: u16,
    ) -> Result<()> {
        let fd = self
            .pty_ids
            .lookup(&id)
            .ok_or(Error::PtyNotFound(id))
            .copied()?;

        // Try TIOCSWINSZ directly on the primary fd first (avoids opening
        // /dev/ttysXXX on every resize). On macOS, fall back to the secondary
        // device path only if the primary ioctl fails.
        #[cfg(target_os = "macos")]
        {
            self.resize_via_secondary(fd, id, cols, rows, xpixel, ypixel)
        }
        #[cfg(not(target_os = "macos"))]
        {
            device::set_winsize(fd, cols, rows, xpixel, ypixel)
        }
    }

    /// macOS-only fallback: retry TIOCSWINSZ on the secondary device path.
    #[cfg(target_os = "macos")]
    fn resize_via_secondary(
        &self,
        fd: RawFd,
        id: PtyId,
        cols: u16,
        rows: u16,
        xpixel: u16,
        ypixel: u16,
    ) -> Result<()> {
        if let Err(primary_err) = device::set_winsize(fd, cols, rows, xpixel, ypixel) {
            let state = self.devices.get(&fd).ok_or(Error::PtyNotFound(id))?;
            let mut secondary_fd;
            loop {
                secondary_fd = unsafe {
                    libc::open(state.secondary_path.as_ptr(), O_RDWR | O_NOCTTY | O_CLOEXEC)
                };
                if secondary_fd >= 0 {
                    break;
                }
                if IoError::last_os_error().raw_os_error().unwrap_or(0) != EINTR {
                    return Err(primary_err);
                }
            }
            let result = device::set_winsize(secondary_fd, cols, rows, xpixel, ypixel);
            unsafe { libc::close(secondary_fd) };
            result?;
        }
        Ok(())
    }

    /// Closes the specified PTY and releases associated resources.
    ///
    /// Removes the fd from the driver and internal tables, asks the reaper
    /// to terminate the child process group asynchronously, and closes the
    /// primary fd. Closing the fd here (rather than after `waitpid`) keeps
    /// the kernel from recycling the fd value while the event loop still
    /// believes it points to this PTY.
    pub fn close(&mut self, pty_id: PtyId) -> Result<()> {
        let Some(fd) = self.pty_ids.lookup(&pty_id).copied() else {
            self.reaper.kill(pty_id);
            return Ok(());
        };

        let driver_res = self.driver.remove(fd);

        self.pty_ids.remove(&fd);
        self.devices.remove(&fd);
        self.write_queues.remove(&fd);
        self.eof_fds.remove(&fd);
        self.preempted_reads.remove(&fd);
        self.preempted_writes.remove(&fd);

        self.reaper.kill(pty_id);

        // Closing the master is what actually signals the slave session
        // (writes return EIO / produce SIGPIPE on the child). Do this AFTER
        // removing the fd from our tables so a concurrent fd recycle by the
        // kernel cannot alias an entry that still exists in the event loop.
        unsafe { libc::close(fd) };

        driver_res
    }

    fn read_fd<H>(&mut self, fd: RawFd, id: PtyId, handler: &mut H) -> ReadOutcome
    where
        H: PtyHandler,
    {
        let deadline = Instant::now() + self.config.read_time_budget;
        let mut total_read = 0usize;
        loop {
            let n = unsafe {
                libc::read(
                    fd,
                    self.read_buf.as_mut_ptr() as *mut c_void,
                    self.read_buf.len(),
                )
            };

            if n == 0 {
                self.eof_fds.insert(fd);
                handler.exit(id);
                return ReadOutcome::Done;
            }

            if n < 0 {
                let errno = IoError::last_os_error().raw_os_error().unwrap_or(0);
                if errno == EINTR {
                    continue;
                }
                if errno == EAGAIN || errno == EWOULDBLOCK {
                    return ReadOutcome::Idle;
                }
                self.eof_fds.insert(fd);
                handler.exit(id);
                return ReadOutcome::Done;
            }

            if !handler.output(id, &self.read_buf[..n as usize]) {
                return ReadOutcome::Preempted;
            }

            total_read += n as usize;
            // Preempt on EITHER limit. The byte budget caps per-fd memory
            // pressure; the time budget caps worst-case latency between
            // iterations (and therefore shutdown responsiveness).
            //
            // The deadline check happens AFTER `handler.output`, so a slow
            // handler call can overshoot the budget. We keep `read_buf`
            // small (see EventLoop::new) so a single syscall + handler call
            // is bounded.
            if total_read >= self.config.read_budget || Instant::now() >= deadline {
                return ReadOutcome::Preempted;
            }
        }
    }

    fn enqueue_write(&mut self, fd: RawFd, data: &[u8]) -> bool {
        let queue = self.write_queues.entry(fd).or_insert_with(|| {
            let _ = self.driver.add(fd, Interest::READ | Interest::WRITE);
            RingQueue::new()
        });
        queue.push(data, self.config.backpressure_limit)
    }

    fn flush_write_queue(&mut self, fd: RawFd) -> FlushOutcome {
        let Some(queue) = self.write_queues.get_mut(&fd) else {
            return FlushOutcome::Done;
        };

        if queue.is_empty() {
            self.write_queues.remove(&fd);
            let _ = self.driver.add(fd, Interest::READ);
            return FlushOutcome::Done;
        }

        let mut iovs = [iovec {
            iov_base: ptr::null_mut(),
            iov_len: 0,
        }; 16];
        let iov_count = queue.prepare_iovecs(&mut iovs);

        let n = unsafe { libc::writev(fd, iovs.as_ptr(), iov_count as i32) };
        if n < 0 {
            let errno = IoError::last_os_error().raw_os_error().unwrap_or(0);
            if errno == EINTR {
                return FlushOutcome::Pending;
            }
            if errno == EAGAIN || errno == EWOULDBLOCK {
                return FlushOutcome::Waiting;
            }
            // Fatal write error (e.g. EIO, EPIPE, EBADF): drop the write queue
            // and stop polling for WRITE to avoid spinning forever.
            self.write_queues.remove(&fd);
            let _ = self.driver.add(fd, Interest::READ);
            return FlushOutcome::Done;
        }
        if n == 0 {
            return FlushOutcome::Waiting;
        }

        let written = n as usize;
        queue.advance(written);

        if queue.is_empty() {
            self.write_queues.remove(&fd);
            let _ = self.driver.add(fd, Interest::READ);
            FlushOutcome::Done
        } else {
            FlushOutcome::Pending
        }
    }
}
