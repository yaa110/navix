use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use anyhow::Result;
#[cfg(target_os = "macos")]
use libc::F_GETFL;
#[cfg(target_os = "macos")]
use libc::F_SETFD;
#[cfg(target_os = "macos")]
use libc::F_SETFL;
#[cfg(target_os = "macos")]
use libc::FD_CLOEXEC;
#[cfg(target_os = "linux")]
use libc::O_CLOEXEC;
use libc::{EAGAIN, EINTR, EPIPE, O_NONBLOCK, c_void};
use navix_pty::{Error, EventLoop, EventLoopConfig, PtyHandler, PtyId, Reaper};
use navix_vte::parser::ParserState;
use rustc_hash::{FxHashMap, FxHashSet};
use tracing::error;
use winit::event_loop::EventLoopProxy;

use crate::{
    collections::Queue,
    term::{
        TerminalGrid, notify,
        pty::{PTY_CREATE_ERROR, PtyContext, PtyRequest},
        vte::{
            handler::TermHandler,
            reset,
            state::{KeyboardState, MouseState, SemanticZone},
            types::MODE_SGR_PIXELS,
        },
    },
};

const QUEUE_CAPACITY: usize = 8192;
/// How long `Worker::shutdown` waits for the worker thread's `run()` to
/// return after setting `should_exit`. The bound accounts for the OS
/// scheduling jitter we see when many workers are draining PTY output
/// (e.g. several panes running `yes`) and being torn down in parallel —
/// the worker thread can't always re-enter its `should_exit` check
/// promptly while the kernel is keeping it busy.
const WORKER_SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Debug)]
pub struct Worker {
    pub queue: Arc<Queue<PtyRequest>>,
    pub pty_count: Arc<AtomicUsize>,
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
    event_loop_proxy: EventLoopProxy,
    needs_redraw: bool,
    dirty_ptys: FxHashSet<PtyId>,
    dirty_since: Option<Instant>,
    last_redraw_request: Instant,
}

impl Worker {
    pub fn spawn(
        name: String,
        reaper: Arc<Reaper>,
        config: Arc<EventLoopConfig>,
        next_pty_id: Arc<AtomicU64>,
        event_loop_proxy: EventLoopProxy,
    ) -> Result<Self> {
        let (wake_rx, wake_tx) = Self::create_wake_pipe()?;
        let queue = Arc::new(Queue::new(QUEUE_CAPACITY));
        let should_exit = Arc::new(AtomicBool::default());
        let mut runner = Runner::new(
            wake_rx,
            Arc::clone(&queue),
            reaper,
            next_pty_id,
            Arc::clone(&should_exit),
            event_loop_proxy,
        );
        Ok(Self {
            wake_tx,
            queue,
            pty_count: Arc::new(AtomicUsize::new(0)),
            should_exit,
            thread: thread::Builder::new().name(name).spawn(move || {
                if let Err(err) = runner.run(config) {
                    error!(error = %err, "worker exited with error");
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
            let n = unsafe { libc::write(fd, buf.as_ptr() as *const c_void, 1) };
            if n > 0 {
                break;
            }

            match io::Error::last_os_error().raw_os_error().unwrap_or(0) {
                EINTR => continue,
                // EAGAIN: pipe is full of pending wake bytes — the worker
                // will read them on its next drain cycle, so a further
                // notify is redundant.
                EPIPE | EAGAIN => break,
                errno => {
                    error!(fd, errno, "wake pipe write failed");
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
                error!(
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
    fn create_wake_pipe() -> Result<(OwnedFd, OwnedFd)> {
        let mut fds = [0i32; 2];
        if unsafe { libc::pipe2(fds.as_mut_ptr(), O_CLOEXEC | O_NONBLOCK) } != 0 {
            return Err(Error::os_error().into());
        }
        unsafe { Ok((OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))) }
    }

    /// Creates a non-blocking, close-on-exec pipe for waking the worker thread.
    #[cfg(target_os = "macos")]
    fn create_wake_pipe() -> Result<(OwnedFd, OwnedFd)> {
        let mut fds = [0i32; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(Error::os_error().into());
        }
        for &fd in &fds {
            let flags = unsafe { libc::fcntl(fd, F_GETFL, 0) };
            if flags >= 0 {
                unsafe {
                    libc::fcntl(fd, F_SETFL, flags | O_NONBLOCK);
                }
            }
            unsafe {
                libc::fcntl(fd, F_SETFD, FD_CLOEXEC);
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
        event_loop_proxy: EventLoopProxy,
    ) -> Self {
        Self {
            contexts: FxHashMap::default(),
            should_exit,
            wake_rx,
            queue,
            reaper,
            next_pty_id,
            event_loop_proxy,
            needs_redraw: false,
            dirty_ptys: FxHashSet::default(),
            dirty_since: None,
            last_redraw_request: Instant::now() - Duration::from_secs(1),
        }
    }

    /// Entry point for a PTY worker thread.
    pub fn run(&mut self, config: Arc<EventLoopConfig>) -> Result<()> {
        let mut event_loop = EventLoop::new(
            config,
            Arc::clone(&self.reaper),
            Arc::clone(&self.next_pty_id),
        )?;

        let wake_fd = self.wake_rx.as_raw_fd();
        event_loop.set_waker(wake_fd)?;

        let mut buf = [0u8; 16384];
        loop {
            self.process_request(&mut event_loop);
            self.process_data(&mut event_loop, &mut buf);

            if self.should_exit.load(Ordering::Acquire) {
                break;
            }

            // Cap redraw wakeups to ~120Hz during flood output (e.g. `yes`,
            // `cat`, `cargo build`) so the AppKit main thread is never starved
            // of keyboard/mouse events. Coalesce freshly-arrived PTY writes for
            // a brief 3ms window so multi-write updates (e.g. `less --mouse`
            // echoing `ESC[<` in one syscall and clearing it to `:` or repainting
            // 0.2ms later) never flash intermediate torn frames on screen.
            const REDRAW_MIN_INTERVAL: Duration = Duration::from_millis(8);
            const OUTPUT_COALESCE_WINDOW: Duration = Duration::from_millis(3);
            // Non-blocking wakeup: `Window::request_redraw()` on macOS
            // dispatches synchronously (`dispatch_sync_f`) onto the main
            // thread, stalling this PTY worker whenever the main thread is busy
            // rendering or cold-filling font/glyph caches.
            if self.needs_redraw && self.last_redraw_request.elapsed() >= REDRAW_MIN_INTERVAL {
                self.event_loop_proxy.wake_up();
                self.last_redraw_request = Instant::now();
                self.needs_redraw = false;
            }

            // Synchronized Output (DEC 2026) safety timeout: if a hung app
            // leaves mode 2026 enabled without sending `CSI ? 2026 l`, flush
            // after 1s so rendering never freezes permanently.
            const SYNC_OUTPUT_TIMEOUT: Duration = Duration::from_millis(1000);
            let mut poll_override: Option<Duration> = None;
            if self.needs_redraw {
                let rem = REDRAW_MIN_INTERVAL.saturating_sub(self.last_redraw_request.elapsed());
                poll_override = Some(poll_override.map_or(rem, |cur| cur.min(rem)));
            }
            if !self.dirty_ptys.is_empty() {
                let frame_rem =
                    REDRAW_MIN_INTERVAL.saturating_sub(self.last_redraw_request.elapsed());
                let coalesce_rem = self.dirty_since.map_or(Duration::ZERO, |since| {
                    OUTPUT_COALESCE_WINDOW.saturating_sub(since.elapsed())
                });
                let ready_rem = frame_rem.max(coalesce_rem);
                let mut soonest: Option<Duration> = None;
                for &pty_id in &self.dirty_ptys {
                    let rem = if let Some(ctx) = self.contexts.get(&pty_id)
                        && ctx.handler.grid.sync_output
                        && ctx.handler.grid.sync_completed_gen == ctx.published_sync_gen
                        && let Some(since) = ctx.handler.grid.sync_output_since
                    {
                        SYNC_OUTPUT_TIMEOUT
                            .saturating_sub(since.elapsed())
                            .max(frame_rem)
                    } else {
                        ready_rem
                    };
                    soonest = Some(soonest.map_or(rem, |cur| cur.min(rem)));
                }
                if let Some(rem) = soonest {
                    poll_override = Some(poll_override.map_or(rem, |cur| cur.min(rem)));
                }
            }
            event_loop.poll_timeout_override = poll_override.map(Some);

            if let Err(err) = event_loop.poll(self) {
                error!(error = %err, "failed to poll event loop");
            }
            event_loop.poll_timeout_override = None;

            if self.should_exit.load(Ordering::Acquire) {
                break;
            }

            // Publish state once both the ~120Hz frame interval and the brief
            // 3ms write-coalescing window have elapsed. While DEC 2026
            // Synchronized Output is active, hold publication until
            // `CSI ? 2026 l` arrives (or the 1s safety timeout expires).
            let coalesce_ready = self
                .dirty_since
                .is_none_or(|since| since.elapsed() >= OUTPUT_COALESCE_WINDOW);
            if !self.dirty_ptys.is_empty()
                && coalesce_ready
                && self.last_redraw_request.elapsed() >= REDRAW_MIN_INTERVAL
            {
                let mut still_syncing = Vec::new();
                for pty_id in self.dirty_ptys.drain() {
                    if let Some(ctx) = self.contexts.get_mut(&pty_id) {
                        let sync_completed =
                            ctx.handler.grid.sync_completed_gen != ctx.published_sync_gen;
                        let sync_timed_out = ctx
                            .handler
                            .grid
                            .sync_output_since
                            .is_none_or(|since| since.elapsed() >= SYNC_OUTPUT_TIMEOUT);
                        if !ctx.handler.grid.sync_output || sync_completed || sync_timed_out {
                            if sync_timed_out && ctx.handler.grid.sync_output && !sync_completed {
                                ctx.handler.grid.sync_output = false;
                                ctx.handler.grid.sync_output_since = None;
                                ctx.handler
                                    .grid
                                    .state
                                    .scrollback
                                    .sync_output
                                    .store(false, Ordering::Release);
                            }
                            Self::publish_context_state(ctx);
                            ctx.published_sync_gen = ctx.handler.grid.sync_completed_gen;
                            self.needs_redraw = true;
                        } else {
                            still_syncing.push(pty_id);
                        }
                    }
                }
                for pty_id in still_syncing {
                    self.dirty_ptys.insert(pty_id);
                }
                if self.dirty_ptys.is_empty() {
                    self.dirty_since = None;
                }
            }

            // Non-blocking wakeup: `Window::request_redraw()` on macOS
            // dispatches synchronously (`dispatch_sync_f`) onto the main
            // thread, stalling this PTY worker whenever the main thread is busy
            // rendering or cold-filling font/glyph caches.
            if self.needs_redraw && self.last_redraw_request.elapsed() >= REDRAW_MIN_INTERVAL {
                self.event_loop_proxy.wake_up();
                self.last_redraw_request = Instant::now();
                self.needs_redraw = false;
            }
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
                error!(id = pty_id.0, error = %err, "failed to close pty on shutdown");
            }
        }

        Ok(())
    }

    fn process_data(&mut self, event_loop: &mut EventLoop, buf: &mut [u8]) {
        for (&pty_id, ctx) in self.contexts.iter_mut() {
            // Write any VTE pending responses back to the PTY
            for resp in ctx.handler.flush_responses() {
                if let Err(err) = event_loop.write(pty_id, &resp) {
                    error!(id = pty_id.0, error = %err, "failed to write VTE response to pty");
                }
            }

            // Flush any previously buffered writes first to preserve byte order.
            if !ctx.pending_write.is_empty() {
                match event_loop.write(pty_id, &ctx.pending_write) {
                    Ok(written) => {
                        ctx.pending_write.drain(..written);
                        if !ctx.pending_write.is_empty() {
                            continue;
                        }
                    },
                    Err(Error::Io(ref err)) if err.kind() == io::ErrorKind::WouldBlock => {
                        continue;
                    },
                    Err(err) => {
                        error!(id = pty_id.0, error = %err, "failed to flush pending write to pty");
                        ctx.pending_write.clear();
                    },
                }
            }

            while let n = ctx.reader.read(buf)
                && n > 0
            {
                match event_loop.write(pty_id, &buf[..n]) {
                    Ok(written) => {
                        if written < n {
                            ctx.pending_write.extend_from_slice(&buf[written..n]);
                            break;
                        }
                    },
                    Err(Error::Io(ref err)) if err.kind() == io::ErrorKind::WouldBlock => {
                        ctx.pending_write.extend_from_slice(&buf[..n]);
                        break;
                    },
                    Err(err) => {
                        error!(id = pty_id.0, error = %err, "failed to write to pty");
                        break;
                    },
                }
            }
        }
    }

    fn process_request(&mut self, event_loop: &mut EventLoop) {
        let mut pending_resizes = FxHashMap::default();
        while let Some(req) = self.queue.pop() {
            match req {
                PtyRequest::Create(payload) => {
                    let args_slice: Vec<&str> = payload.args.iter().map(|s| s.as_ref()).collect();
                    let envs_slice: Vec<(&str, &str)> = payload
                        .envs
                        .iter()
                        .map(|(k, v)| (k.as_ref(), v.as_ref()))
                        .collect();
                    let xpixel = ((payload.cols as f32) * payload.cell_width)
                        .round()
                        .clamp(0.0, u16::MAX as f32) as u16;
                    let ypixel = ((payload.rows as f32) * payload.cell_height)
                        .round()
                        .clamp(0.0, u16::MAX as f32) as u16;
                    match event_loop.create_pty_in_dir(
                        &payload.command,
                        &args_slice,
                        &envs_slice,
                        payload.login,
                        payload.cols,
                        payload.rows,
                        xpixel,
                        ypixel,
                        payload.cwd.as_deref(),
                    ) {
                        Ok(pty_id) => {
                            if let Some((fd, shell_pid)) = event_loop.pty_process(pty_id) {
                                payload.process_info.primary_fd.store(fd, Ordering::Release);
                                payload
                                    .process_info
                                    .shell_pid
                                    .store(shell_pid, Ordering::Release);
                            }
                            let grid = TerminalGrid::new(
                                payload.cols as usize,
                                payload.rows as usize,
                                payload.cell_width,
                                payload.cell_height,
                                payload.scrollback_capacity,
                            );
                            *payload
                                .scrollback_source
                                .write()
                                .unwrap_or_else(|e| e.into_inner()) =
                                Arc::clone(&grid.scrollback());
                            let handler = TermHandler::new(grid);

                            self.contexts.insert(
                                pty_id,
                                PtyContext {
                                    parser_state: ParserState::default(),
                                    reader: payload.reader,
                                    handler,
                                    scrollback_source: Arc::clone(&payload.scrollback_source),
                                    extra_table_source: Arc::clone(&payload.extra_table_source),
                                    published_extra_len: 0,
                                    published_title: String::new(),
                                    published_working_dir: None,
                                    published_kitty_gen: 0,
                                    published_hyperlink_len: 0,
                                    published_prompt_len: 0,
                                    published_sync_gen: 0,
                                    pending_write: Vec::new(),
                                    process_info: Arc::clone(&payload.process_info),
                                },
                            );

                            // Shell integration is sourced via environment variables
                            // (BASH_ENV, ZDOTDIR, ENV) set at PTY spawn time by Shell::new /
                            // Shell::default — no stdin injection needed here.
                            payload.result.store(pty_id.0, Ordering::Release);
                            payload.parked_thread.unpark();
                        },
                        Err(err) => {
                            error!(error = %err, "failed to create pty");
                            payload.result.store(PTY_CREATE_ERROR, Ordering::Release);
                            payload.parked_thread.unpark();
                        },
                    }
                },
                PtyRequest::Close(pty_id) => {
                    pending_resizes.remove(&pty_id);
                    self.dirty_ptys.remove(&pty_id);
                    if self.dirty_ptys.is_empty() {
                        self.dirty_since = None;
                    }
                    if let Some(ctx) = self.contexts.remove(&pty_id) {
                        ctx.process_info.primary_fd.store(-1, Ordering::Release);
                        ctx.process_info.shell_pid.store(0, Ordering::Release);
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
                        error!(id = pty_id.0, error = %err, "failed to close pty");
                    }
                },
                PtyRequest::Resize(payload) => {
                    pending_resizes.insert(payload.pty_id, payload);
                },
                PtyRequest::Clear(pty_id) => {
                    if let Some(ctx) = self.contexts.get_mut(&pty_id) {
                        let was_closed = ctx
                            .handler
                            .grid
                            .scrollback()
                            .is_closed
                            .load(Ordering::Acquire);
                        ctx.handler.grid.erase_display(2);
                        ctx.handler.grid.erase_display(3);
                        ctx.handler
                            .graphics
                            .clear_screen_placements(ctx.handler.grid.is_alt);
                        if !ctx.handler.grid.is_alt {
                            ctx.handler.shell.semantic_zones.clear();
                            ctx.published_prompt_len = usize::MAX;
                        }
                        ctx.handler
                            .grid
                            .scrollback()
                            .reader
                            .store(0, Ordering::Release);
                        let new_sb = Arc::clone(&ctx.handler.grid.scrollback());
                        if was_closed {
                            new_sb.is_closed.store(true, Ordering::Release);
                        }
                        *ctx.scrollback_source
                            .write()
                            .unwrap_or_else(|e| e.into_inner()) = new_sb;
                        Self::publish_context_state(ctx);
                        self.needs_redraw = true;
                    }
                },
                PtyRequest::Reset(pty_id) => {
                    if let Some(ctx) = self.contexts.get_mut(&pty_id) {
                        let was_closed = ctx
                            .handler
                            .grid
                            .scrollback()
                            .is_closed
                            .load(Ordering::Acquire);
                        ctx.parser_state = ParserState::new();
                        reset::hard(&mut ctx.handler);
                        let new_sb = Arc::clone(&ctx.handler.grid.scrollback());
                        if was_closed {
                            new_sb.is_closed.store(true, Ordering::Release);
                        }
                        *ctx.scrollback_source
                            .write()
                            .unwrap_or_else(|e| e.into_inner()) = new_sb;
                        Self::publish_context_state(ctx);
                        self.needs_redraw = true;
                    }
                },
                PtyRequest::PreloadHistory(payload) => {
                    if let Some(ctx) = self.contexts.get_mut(&payload.pty_id) {
                        let was_closed = ctx
                            .handler
                            .grid
                            .scrollback()
                            .is_closed
                            .load(Ordering::Acquire);
                        let old_first_row = ctx.handler.grid.scrollback().first_row();
                        let prepend = ctx.handler.grid.prepend_history(&payload.lines);
                        let mut shifted_existing = false;
                        for placement in &mut ctx.handler.graphics.placements {
                            if placement.is_alt {
                                continue;
                            }
                            let old_logical = placement.anchor_row.saturating_sub(old_first_row);
                            placement.anchor_row = prepend.added_rows + old_logical;
                            shifted_existing = true;
                        }
                        if shifted_existing {
                            ctx.handler.graphics.generation =
                                ctx.handler.graphics.generation.wrapping_add(1);
                        }
                        if let Some(kitty) = payload.kitty_images {
                            for img in kitty.images {
                                ctx.handler.graphics.alloc_id(img.id);
                                ctx.handler.graphics.insert_image(img);
                            }
                            for mut placement in kitty.placements {
                                if !placement.resolve_restored_line(&prepend.line_spans) {
                                    continue;
                                }
                                ctx.handler.graphics.add_placement(placement);
                            }
                        }
                        let new_sb = Arc::clone(&ctx.handler.grid.scrollback());
                        if was_closed {
                            new_sb.is_closed.store(true, Ordering::Release);
                        }
                        *ctx.scrollback_source
                            .write()
                            .unwrap_or_else(|e| e.into_inner()) = new_sb;
                        Self::publish_context_state(ctx);
                        self.needs_redraw = true;
                    }
                    payload.done.store(true, Ordering::Release);
                },
            }
        }

        let _num_resizes = pending_resizes.len();

        for (pty_id, payload) in pending_resizes {
            let mut resized = false;
            let mut xpixel = 0u16;
            let mut ypixel = 0u16;
            if let Some(ctx) = self.contexts.get_mut(&pty_id) {
                let target_cols = (payload.cols as usize).max(1);
                let target_rows = (payload.rows as usize).max(1);
                if ctx.handler.grid.cols() == target_cols && ctx.handler.grid.rows() == target_rows
                {
                    continue;
                }
                let was_closed = ctx
                    .handler
                    .grid
                    .scrollback()
                    .is_closed
                    .load(Ordering::Acquire);
                let old_cursor_row = ctx.handler.grid.cursor.row;
                let old_first_row = ctx.handler.grid.scrollback().first_row();
                let had_main_images = !ctx.handler.grid.is_alt
                    && ctx.handler.graphics.placements.iter().any(|p| !p.is_alt);
                ctx.handler.grid.resize(target_cols, target_rows);
                if had_main_images {
                    let delta = ctx.handler.grid.cursor.row as isize - old_cursor_row as isize;
                    let new_first_row = ctx.handler.grid.scrollback().first_row();
                    if delta != 0 {
                        for p in &mut ctx.handler.graphics.placements {
                            if !p.is_alt {
                                let old_logical = p.anchor_row.saturating_sub(old_first_row);
                                let new_logical = (old_logical as isize + delta).max(0) as usize;
                                p.anchor_row = new_first_row + new_logical;
                            }
                        }
                        ctx.handler.graphics.generation =
                            ctx.handler.graphics.generation.wrapping_add(1);
                    }
                }
                xpixel = ((payload.cols as f32) * ctx.handler.grid.cell_width)
                    .round()
                    .clamp(0.0, u16::MAX as f32) as u16;
                ypixel = ((payload.rows as f32) * ctx.handler.grid.cell_height)
                    .round()
                    .clamp(0.0, u16::MAX as f32) as u16;
                let new_sb = Arc::clone(&ctx.handler.grid.scrollback());
                if was_closed {
                    new_sb.is_closed.store(true, Ordering::Release);
                }
                *ctx.scrollback_source
                    .write()
                    .unwrap_or_else(|e| e.into_inner()) = new_sb;
                ctx.published_working_dir = None;
                ctx.published_hyperlink_len = 0;
                ctx.published_prompt_len = usize::MAX;
                Self::publish_context_state(ctx);
                self.needs_redraw = true;
                resized = true;
            }

            // Apply kernel TIOCSWINSZ / SIGWINCH synchronously with grid.resize
            // so the shell never redraws for a stale column width into an
            // already-shrunk grid (which causes extra wraps and duplicated
            // prompt lines during pane drags).
            if resized
                && let Err(err) = event_loop.resize_with_pixels(
                    pty_id,
                    payload.cols,
                    payload.rows,
                    xpixel,
                    ypixel,
                )
            {
                error!(id = pty_id.0, error = %err, payload.cols, payload.rows, "failed to resize pty");
            }
        }
    }
}

impl Runner {
    fn publish_context_state(ctx: &mut PtyContext) {
        ctx.handler.grid.sync_alt_to_scrollback();
        let grid_sb = ctx.handler.grid.scrollback();
        // `exit_alt()` can replace `grid.state.scrollback` with a freshly
        // reflowed buffer when the window was resized while in alt screen.
        // Keep `ctx.scrollback_source` synced so the GUI never stays pinned to
        // the old dead scrollback buffer.
        let needs_swap = {
            let current = ctx
                .scrollback_source
                .read()
                .unwrap_or_else(|e| e.into_inner());
            !Arc::ptr_eq(&current, &grid_sb)
        };
        if needs_swap {
            let mut source = ctx
                .scrollback_source
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if source.is_closed.load(Ordering::Acquire) {
                grid_sb.is_closed.store(true, Ordering::Release);
            }
            *source = Arc::clone(&grid_sb);
        }
        grid_sb.keyboard_state.store(
            ctx.handler.build_keyboard_encoder().pack(),
            Ordering::Release,
        );

        let (cursor_row, cursor_col) = if ctx.handler.grid.is_alt {
            (
                ctx.handler.grid.alt.state.cursor_row,
                ctx.handler.grid.alt.state.cursor_col,
            )
        } else {
            (ctx.handler.grid.cursor.row, ctx.handler.grid.cursor.col)
        };
        let cursor_packed = (cursor_row as u64 & 0xffffffff)
            | ((cursor_col as u64 & 0xffff) << 32)
            | ((ctx.handler.cursor.shape as u64 & 0x7) << 48)
            | (if ctx.handler.cursor.visible {
                1u64 << 51
            } else {
                0
            })
            | (if ctx.handler.cursor.blink.is_some() {
                1u64 << 52
            } else {
                0
            })
            | (if ctx.handler.cursor.blink == Some(true) {
                1u64 << 53
            } else {
                0
            });
        let sb = ctx.handler.grid.scrollback();
        if ctx.handler.window.title != ctx.published_title {
            *sb.title.lock().unwrap_or_else(|e| e.into_inner()) = ctx.handler.window.title.clone();
            sb.title_gen.fetch_add(1, Ordering::Release);
            ctx.published_title = ctx.handler.window.title.clone();
        }
        if needs_swap || ctx.handler.shell.working_dir != ctx.published_working_dir {
            let parsed = ctx
                .handler
                .shell
                .working_dir
                .as_deref()
                .and_then(parse_osc7_working_dir);
            *sb.working_dir.lock().unwrap_or_else(|e| e.into_inner()) = parsed;
            ctx.published_working_dir = ctx.handler.shell.working_dir.clone();
        }
        let graphics_gen = ctx.handler.graphics.generation;
        if needs_swap
            || graphics_gen != ctx.published_kitty_gen
            || sb.kitty_gen.load(Ordering::Acquire) != graphics_gen
        {
            *sb.kitty_images.write().unwrap_or_else(|e| e.into_inner()) =
                Arc::new(ctx.handler.graphics.snapshot());
            sb.kitty_gen.store(graphics_gen, Ordering::Release);
            ctx.published_kitty_gen = graphics_gen;
        }
        let hl_len = ctx.handler.hyperlink.urls.len();
        if (needs_swap && hl_len > 0) || hl_len != ctx.published_hyperlink_len {
            *sb.hyperlinks.write().unwrap_or_else(|e| e.into_inner()) =
                ctx.handler.hyperlink.urls.clone();
            ctx.published_hyperlink_len = hl_len;
        }
        let zone_len = ctx.handler.shell.semantic_zones.len();
        if (needs_swap && zone_len > 0) || zone_len != ctx.published_prompt_len {
            let mut rows: Vec<usize> = ctx
                .handler
                .shell
                .semantic_zones
                .iter()
                .filter_map(|&(row, kind)| matches!(kind, SemanticZone::PromptStart).then_some(row))
                .collect();
            rows.sort_unstable();
            rows.dedup();
            *sb.prompt_rows.write().unwrap_or_else(|e| e.into_inner()) = rows;
            ctx.published_prompt_len = zone_len;
        }
        let active_prompt = if ctx.handler.grid.is_alt {
            sb.active_prompt_start.load(Ordering::Acquire)
        } else {
            ctx.handler.grid.published_active_prompt_start()
        };
        sb.active_prompt_start
            .store(active_prompt, Ordering::Release);
        let main_cursor_row = if ctx.handler.grid.is_alt {
            ctx.handler.grid.saved_main_row
        } else {
            ctx.handler.grid.cursor.row
        };
        sb.main_cursor_row.store(main_cursor_row, Ordering::Release);
        let progress_packed: u16 = match ctx.handler.shell.progress {
            Some((state, pct)) => ((state as u16) << 8) | ((pct.min(100) as u16) & 0x7f),
            None => 0,
        };
        sb.progress_state.store(progress_packed, Ordering::Release);
        if !ctx.handler.shell.notifications.is_empty() {
            for (title, body) in ctx.handler.shell.notifications.drain(..) {
                notify::send_desktop_notification(&title, &body);
            }
        }
        if ctx.handler.output.bell_pending {
            ctx.handler.output.bell_pending = false;
            sb.bell_gen.fetch_add(1, Ordering::Release);
        }
        let pointer_code = encode_pointer_shape(ctx.handler.mouse.shape.as_deref());
        sb.pointer_shape.store(pointer_code, Ordering::Release);
        let previous = sb.cursor_state.swap(cursor_packed, Ordering::Release);
        if previous != cursor_packed {
            sb.cursor_gen.fetch_add(1, Ordering::Release);
        }

        // Fast path: skip the RwLock::write completely whenever extra_table has
        // not changed; when only new entries were appended, extend O(delta)
        // instead of cloning the full Vec.
        let cur_extra_len = ctx.handler.grid.extra_table.len();
        if cur_extra_len != ctx.published_extra_len || ctx.handler.grid.extra_dirty {
            let mut shared = ctx
                .extra_table_source
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if !ctx.handler.grid.extra_dirty
                && cur_extra_len > ctx.published_extra_len
                && shared.len() == ctx.published_extra_len
            {
                shared.extend_from_slice(&ctx.handler.grid.extra_table[ctx.published_extra_len..]);
            } else {
                shared.clone_from(&ctx.handler.grid.extra_table);
            }
            ctx.published_extra_len = cur_extra_len;
            ctx.handler.grid.extra_dirty = false;
        }
    }
}

impl PtyHandler for Runner {
    fn output(&mut self, id: PtyId, data: &[u8]) -> bool {
        if let Some(ctx) = self.contexts.get_mut(&id) {
            ctx.handler.grid.state.last_marked_row.set(None);
            ctx.parser_state = navix_vte::parse(&ctx.parser_state, data, &mut ctx.handler);
            // Publish keyboard/mouse mode flags immediately so the GUI thread
            // never forwards stale mouse tracking sequences (e.g. `\x1b[<...`)
            // while redraw publication is throttled or held by DEC 2026 sync output.
            let packed = ctx.handler.build_keyboard_encoder().pack();
            ctx.handler
                .grid
                .scrollback()
                .keyboard_state
                .store(packed, Ordering::Release);
            let source_sb = ctx
                .scrollback_source
                .read()
                .unwrap_or_else(|e| e.into_inner());
            source_sb.keyboard_state.store(packed, Ordering::Release);
            if self.dirty_ptys.is_empty() {
                self.dirty_since = Some(Instant::now());
            }
            self.dirty_ptys.insert(id);
        }
        true
    }

    fn exit(&mut self, id: PtyId) {
        if let Some(ctx) = self.contexts.get_mut(&id) {
            ctx.parser_state = ParserState::new();
            ctx.handler.mouse = MouseState::default();
            ctx.handler.keyboard = KeyboardState::default();
            ctx.handler.modes &= !MODE_SGR_PIXELS;
            ctx.handler.shell.progress = None;
            ctx.handler.grid.sync_output = false;
            ctx.handler.grid.sync_output_since = None;
            let packed = ctx.handler.build_keyboard_encoder().pack();
            let sb = ctx.handler.grid.scrollback();
            sb.keyboard_state.store(packed, Ordering::Release);
            sb.sync_output.store(false, Ordering::Release);
            sb.progress_state.store(0, Ordering::Release);
            sb.is_closed.store(true, Ordering::Release);
            let source_sb = ctx
                .scrollback_source
                .read()
                .unwrap_or_else(|e| e.into_inner());
            source_sb.keyboard_state.store(packed, Ordering::Release);
            self.needs_redraw = true;
        }
    }
}

/// Encodes a CSS/X11 OSC 22 mouse cursor name into a compact `u8` code
/// (`0` = default/unset).
fn encode_pointer_shape(shape: Option<&str>) -> u8 {
    let Some(name) = shape else {
        return 0;
    };
    // Multiple comma-separated fallbacks may be given (e.g. "pointer,hand2").
    for part in name.split(',') {
        let code = match part.trim().to_ascii_lowercase().as_str() {
            "" | "default" | "left_ptr" | "arrow" => 0,
            "text" | "xterm" | "ibeam" => 1,
            "pointer" | "hand" | "hand1" | "hand2" => 2,
            "wait" | "watch" => 3,
            "progress" | "left_ptr_watch" => 4,
            "crosshair" | "cross" | "tcross" => 5,
            "move" | "fleur" => 6,
            "grab" | "openhand" => 7,
            "grabbing" | "closedhand" => 8,
            "not-allowed" | "crossed_circle" => 9,
            "no-drop" => 10,
            "help" | "question_arrow" => 11,
            "all-scroll" => 12,
            "col-resize" | "sb_h_double_arrow" => 13,
            "row-resize" | "sb_v_double_arrow" => 14,
            "ew-resize" | "h_double_arrow" => 15,
            "ns-resize" | "v_double_arrow" => 16,
            "nesw-resize" => 17,
            "nwse-resize" => 18,
            "n-resize" | "top_side" => 19,
            "s-resize" | "bottom_side" => 20,
            "e-resize" | "right_side" => 21,
            "w-resize" | "left_side" => 22,
            "ne-resize" | "top_right_corner" => 23,
            "nw-resize" | "top_left_corner" => 24,
            "se-resize" | "bottom_right_corner" => 25,
            "sw-resize" | "bottom_left_corner" => 26,
            "zoom-in" => 27,
            "zoom-out" => 28,
            "cell" | "plus" => 29,
            "copy" => 30,
            "alias" => 31,
            "context-menu" => 32,
            "vertical-text" => 33,
            _ => continue,
        };
        return code;
    }
    0
}

/// Parses an OSC 7 payload (e.g. `file://hostname/Users/foo/my%20dir` or a
/// bare `/path`) into a decoded absolute directory path.
///
/// Host existence checks are deferred to host-side callers (`PaneState`) so
/// guest paths emitted by Linux Machine VM panes (e.g. `/home/navix/...`) are
/// preserved across pane splits and session restores.
fn parse_osc7_working_dir(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let encoded_path = if let Some(rest) = trimmed.strip_prefix("file://") {
        // Format: `file://[hostname]/abs/path`
        let slash = rest.find('/')?;
        &rest[slash..]
    } else if trimmed.starts_with('/') {
        trimmed
    } else {
        return None;
    };

    let mut bytes = Vec::with_capacity(encoded_path.len());
    let raw_bytes = encoded_path.as_bytes();
    let mut i = 0;
    while i < raw_bytes.len() {
        if raw_bytes[i] == b'%'
            && i + 2 < raw_bytes.len()
            && let (Some(hi), Some(lo)) = (
                (raw_bytes[i + 1] as char).to_digit(16),
                (raw_bytes[i + 2] as char).to_digit(16),
            )
        {
            bytes.push(((hi << 4) | lo) as u8);
            i += 3;
            continue;
        }
        bytes.push(raw_bytes[i]);
        i += 1;
    }
    let decoded = String::from_utf8(bytes).ok()?;
    (decoded.starts_with('/') && !decoded.contains('\0')).then_some(decoded)
}

#[cfg(test)]
mod tests {
    use super::parse_osc7_working_dir;

    #[test]
    fn parse_osc7_preserves_guest_paths_and_decodes_percent_escapes() {
        assert_eq!(
            parse_osc7_working_dir("file://navix/home/navix/my%20project"),
            Some("/home/navix/my project".to_owned())
        );
        assert_eq!(
            parse_osc7_working_dir("file://ubuntu/var/log/100%25"),
            Some("/var/log/100%".to_owned())
        );
        assert_eq!(
            parse_osc7_working_dir("/etc/nginx"),
            Some("/etc/nginx".to_owned())
        );
        assert_eq!(parse_osc7_working_dir("relative/path"), None);
        assert_eq!(parse_osc7_working_dir("file://navix/foo%00bar"), None);
    }
}
