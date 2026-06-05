use std::{
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use rustc_hash::FxHashMap;
use zepix_pty::{Error, EventLoop, EventLoopConfig, PtyHandler, PtyId, Reaper, ShellIntegration};
use zepix_vte::parser::ParserState;

use crate::{
    collections::Queue,
    term::{
        TerminalGrid,
        pty::{PTY_CREATE_ERROR, PtyContext, PtyRequest},
        vte::handler::TermHandler,
    },
};

const QUEUE_CAPACITY: usize = 8192;
/// How long `Worker::shutdown` waits for the worker thread's `run()` to
/// return after setting `should_exit`. The bound accounts for the OS
/// scheduling jitter we see when many workers are draining PTY output
/// (e.g. several panes running `yes`) and being torn down in parallel —
/// the worker thread can't always re-enter its `should_exit` check
/// promptly while the kernel is keeping it busy.
const WORKER_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub struct Worker {
    pub queue: Arc<Queue<PtyRequest>>,
    wake_tx: OwnedFd,
    should_exit: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// Processes data and requests.
///
/// Owns the [`EventLoop`] and all PTY FDs. Handles VT parsing, input
/// forwarding, and device lifecycle via commands from the GUI thread.
struct Runner {
    should_exit: Arc<AtomicBool>,
    contexts: FxHashMap<PtyId, PtyContext>,
    queue: Arc<Queue<PtyRequest>>,
    reaper: Arc<Reaper>,
    next_pty_id: Arc<AtomicU64>,
    wake_rx: OwnedFd,
}

impl Worker {
    pub fn spawn(
        name: String,
        reaper: Arc<Reaper>,
        config: Arc<EventLoopConfig>,
        next_pty_id: Arc<AtomicU64>,
    ) -> anyhow::Result<Self> {
        let (wake_rx, wake_tx) = Self::create_wake_pipe()?;
        let queue = Arc::new(Queue::new(QUEUE_CAPACITY));
        let should_exit = Arc::new(AtomicBool::default());
        let mut runner = Runner::new(
            wake_rx,
            Arc::clone(&queue),
            reaper,
            next_pty_id,
            Arc::clone(&should_exit),
        );
        Ok(Self {
            wake_tx,
            queue,
            should_exit,
            thread: thread::Builder::new().name(name).spawn(move || {
                if let Err(err) = runner.run(config) {
                    tracing::error!(error = %err, "worker exited with error");
                }
            })?,
        })
    }

    /// Writes 1 byte to the wake pipe to unblock the worker thread from poll().
    ///
    /// The worker drains the pipe on every poll cycle so each notify reliably
    /// produces a fresh edge for edge-triggered drivers (mio EPOLLET / EV_CLEAR).
    pub fn notify(&self) {
        let buf = [1u8; 1];
        let fd = self.wake_tx.as_raw_fd();
        loop {
            let n = unsafe { libc::write(fd, buf.as_ptr() as *const libc::c_void, 1) };
            if n > 0 {
                break;
            }

            match std::io::Error::last_os_error().raw_os_error().unwrap_or(0) {
                libc::EINTR => continue,
                // EAGAIN: pipe is full of pending wake bytes — the worker
                // will read them on its next drain cycle, so a further
                // notify is redundant.
                libc::EPIPE | libc::EAGAIN => break,
                errno => {
                    tracing::error!(fd, errno, "wake pipe write failed");
                    break;
                },
            }
        }
    }

    /// Returns waker file descriptor.
    pub fn waker(&self) -> RawFd {
        self.wake_tx.as_raw_fd()
    }

    pub fn shutdown(self) {
        let start = Instant::now();

        self.should_exit.store(true, Ordering::Release);
        self.notify();

        loop {
            if self.thread.is_finished() {
                let _ = self.thread.join();
                break;
            }

            if start.elapsed() >= WORKER_SHUTDOWN_TIMEOUT {
                // Detach: the OS will tear the thread down when the process
                // exits. We deliberately do NOT call pthread_cancel — it is
                // undefined behaviour to cancel a Rust thread (poisons locks,
                // skips drops, can corrupt allocator state).
                tracing::error!(
                    "worker thread ({}) did not exit within {:?}, detaching",
                    self.thread.thread().name().unwrap_or_default(),
                    WORKER_SHUTDOWN_TIMEOUT,
                );
                break;
            }

            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Creates a non-blocking, close-on-exec pipe for waking the worker thread.
    #[cfg(target_os = "linux")]
    fn create_wake_pipe() -> anyhow::Result<(OwnedFd, OwnedFd)> {
        let mut fds = [0i32; 2];
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
            return Err(Error::os_error().into());
        }
        unsafe { Ok((OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))) }
    }

    /// Creates a non-blocking, close-on-exec pipe for waking the worker thread.
    #[cfg(target_os = "macos")]
    fn create_wake_pipe() -> anyhow::Result<(OwnedFd, OwnedFd)> {
        let mut fds = [0i32; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(Error::os_error().into());
        }
        for &fd in &fds {
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL, 0) };
            if flags >= 0 {
                unsafe {
                    libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
                }
            }
            unsafe {
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
        }
        unsafe { Ok((OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))) }
    }
}

impl Runner {
    pub fn new(
        wake_rx: OwnedFd,
        queue: Arc<Queue<PtyRequest>>,
        reaper: Arc<Reaper>,
        next_pty_id: Arc<AtomicU64>,
        should_exit: Arc<AtomicBool>,
    ) -> Self {
        Self {
            contexts: FxHashMap::default(),
            should_exit,
            wake_rx,
            queue,
            reaper,
            next_pty_id,
        }
    }

    /// Entry point for a PTY worker thread.
    pub fn run(&mut self, config: Arc<EventLoopConfig>) -> anyhow::Result<()> {
        let mut event_loop = EventLoop::new(
            config,
            Arc::clone(&self.reaper),
            Arc::clone(&self.next_pty_id),
        )?;

        let wake_fd = self.wake_rx.as_raw_fd();
        event_loop.set_waker(wake_fd)?;

        let mut buf = [0u8; 4096];
        loop {
            // Drain the request queue FIRST so any Close requests pushed
            // during shutdown are processed before we honour `should_exit`.
            self.process_request(&mut event_loop);

            if self.should_exit.load(Ordering::Acquire) {
                break;
            }

            if let Err(err) = event_loop.poll(self) {
                tracing::error!(error = %err, "failed to poll event loop");
            }

            self.process_data(&mut event_loop, &mut buf);
        }

        // Tear down any PTYs still owned by this worker so primary fds are
        // closed and children are killed even if PtyHandle::drop didn't fire
        // (e.g. on panic-driven shutdown). Drops are deferred to background
        // threads for the same reason as the in-loop Close path — the run
        // loop has already exited here, but the worker thread is still
        // counted as "running" by the shutdown poller until this function
        // returns.
        let remaining: Vec<PtyId> = self.contexts.keys().copied().collect();
        for pty_id in remaining {
            if let Some(ctx) = self.contexts.remove(&pty_id) {
                let _ = thread::Builder::new()
                    .name(format!("pty-drop-{}", pty_id.0))
                    .spawn(move || drop(ctx));
            }
            if let Err(err) = event_loop.close(pty_id) {
                tracing::error!(id = pty_id.0, error = %err, "failed to close pty on shutdown");
            }
        }

        Ok(())
    }

    fn process_data(&mut self, event_loop: &mut EventLoop, buf: &mut [u8]) {
        for (&pty_id, ctx) in self.contexts.iter_mut() {
            while let n = ctx.reader.read(buf)
                && n > 0
            {
                if let Err(err) = event_loop.write(pty_id, &buf[..n]) {
                    tracing::error!(id = pty_id.0, error = %err, "failed to write to pty");
                    break;
                }
            }
        }
    }

    fn process_request(&mut self, event_loop: &mut EventLoop) {
        while let Some(req) = self.queue.pop() {
            match req {
                PtyRequest::Create(payload) => {
                    let args_slice: Vec<&str> = payload.args.iter().map(|s| s.as_ref()).collect();
                    let envs_slice: Vec<(&str, &str)> = payload
                        .envs
                        .iter()
                        .map(|(k, v)| (k.as_ref(), v.as_ref()))
                        .collect();
                    match event_loop.create_pty(
                        &payload.command,
                        &args_slice,
                        &envs_slice,
                        payload.login,
                        payload.cols,
                        payload.rows,
                    ) {
                        Ok(pty_id) => {
                            if let Err(err) =
                                ShellIntegration::inject_clear_screen(event_loop, pty_id)
                            {
                                tracing::error!(error = %err, "failed to inject pty post creation payload");
                            }

                            if !payload.integration.is_empty()
                                && let Err(err) =
                                    event_loop.write(pty_id, payload.integration.as_bytes())
                            {
                                tracing::error!(error = %err, "failed to inject shell integration script");
                            }

                            let grid = TerminalGrid::new(
                                payload.cols as usize,
                                payload.rows as usize,
                                payload.cell_width,
                                payload.cell_height,
                                payload.scrollback_capacity,
                            );
                            let _ = payload.scrollback.set(Arc::clone(&grid.scrollback));
                            let handler = TermHandler::new(grid);

                            // Insert the context BEFORE waking the GUI: as soon as
                            // the GUI sees `result`, it holds a PtyHandle and can
                            // call `write()`, which lands input in the ring buffer
                            // and notifies us. If `contexts` did not yet contain
                            // this pty when the next `process_data` ran, the input
                            // would sit undrained until a later cycle — and on a
                            // busy worker the visible effect is that the new pane
                            // appears unresponsive to its first keystrokes.
                            self.contexts.insert(
                                pty_id,
                                PtyContext {
                                    parser_state: ParserState::default(),
                                    reader: payload.reader,
                                    handler,
                                },
                            );

                            payload.result.store(pty_id.0, Ordering::Release);
                            payload.parked_thread.unpark();
                        },
                        Err(err) => {
                            tracing::error!(error = %err, "failed to create pty");
                            payload.result.store(PTY_CREATE_ERROR, Ordering::Release);
                            payload.parked_thread.unpark();
                        },
                    }
                },
                PtyRequest::Close(pty_id) => {
                    if let Some(ctx) = self.contexts.remove(&pty_id) {
                        // Move the PtyContext to a background thread for Drop.
                        // The terminal grid + scrollback can be tens of MB; freeing
                        // them on the worker would block the run loop (and the
                        // `should_exit` check) for the duration of the dealloc.
                        // When several panes close at once on shutdown, those
                        // synchronous drops add up to past the shutdown budget.
                        let _ = thread::Builder::new()
                            .name(format!("pty-drop-{}", pty_id.0))
                            .spawn(move || drop(ctx));
                    }
                    if let Err(err) = event_loop.close(pty_id) {
                        tracing::error!(id = pty_id.0, error = %err, "failed to close pty");
                    }
                },
                PtyRequest::Resize(payload) => {
                    if let Some(ctx) = self.contexts.get_mut(&payload.pty_id) {
                        ctx.handler
                            .grid
                            .resize(payload.cols as usize, payload.rows as usize);
                    }
                    if let Err(err) = event_loop.resize(payload.pty_id, payload.cols, payload.rows)
                    {
                        tracing::error!(id = payload.pty_id.0, error = %err, payload.cols, payload.rows, "failed to resize pty");
                    }
                },
            }
        }
    }
}

impl PtyHandler for Runner {
    fn output(&mut self, id: PtyId, data: &[u8]) -> bool {
        if let Some(ctx) = self.contexts.get_mut(&id) {
            ctx.parser_state = zepix_vte::parse(&ctx.parser_state, data, &mut ctx.handler);
        }
        true
    }
}
