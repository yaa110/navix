use std::{
    cell::Cell,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use navix_pty::{EventLoopConfig, PtyId, Reaper};

use crate::{
    collections::RingBuffer,
    term::{
        pty::{
            CreateRequestPayload, PtyHandle, PtyProcessInfo, PtyRequest, ResizeRequestPayload,
            Selection, Worker,
        },
        scrollback::{CellExtra, ScrollbackBuffer},
    },
};

const BUFFER_SIZE: usize = 1024 * 1024;
pub const PTY_CREATE_PENDING: u64 = u64::MAX;
pub const PTY_CREATE_ERROR: u64 = u64::MAX - 1;

/// Manages a pool of worker threads, each running a single PTY event loop.
///
/// Each thread exclusively owns its [`EventLoop`] and all PTY FDs. The GUI
/// thread communicates with workers via lock-free SPSC queues and a per-thread
/// wake pipe.
///
/// A single shared `next_pty_id` atomic counter feeds every worker's event
/// loop, guaranteeing globally-unique [`PtyId`]s. The [`Reaper`] keys on
/// `PtyId`, so a collision across workers would let one worker's `close`
/// tear down another worker's child.
#[derive(Debug)]
pub struct ThreadPool {
    workers: Vec<Worker>,
    is_shutting_down: AtomicBool,
    pty_create_timeout: Duration,
}

impl ThreadPool {
    /// Creates a new thread pool with `num_threads` workers, each running an
    /// independent PTY event loop.
    pub fn new(
        mut num_threads: usize,
        config: EventLoopConfig,
        event_loop_proxy: winit::event_loop::EventLoopProxy,
    ) -> anyhow::Result<Self> {
        let config = Arc::new(config);
        let reaper = Arc::new(Reaper::default());
        let next_pty_id = Arc::new(AtomicU64::new(0));

        // Eagerly warm the 48 KiB Unicode width LUT off the hot path so the
        // first non-ASCII stream (e.g. `vtebench unicode`) never hits lazy
        // `OnceLock` initialization on a PTY worker thread.
        let _ = thread::Builder::new()
            .name("unicode-lut-warm".into())
            .spawn(crate::term::scrollback::prewarm_char_width_lut);

        if num_threads == 0 {
            num_threads = thread::available_parallelism()
                .map(|cpus| cpus.get())
                .unwrap_or_else(|_| num_cpus::get());
        }

        let mut workers = Vec::with_capacity(num_threads);
        for thread_index in 0..num_threads {
            workers.push(Worker::spawn(
                format!("pty-worker-{thread_index}"),
                Arc::clone(&reaper),
                Arc::clone(&config),
                Arc::clone(&next_pty_id),
                event_loop_proxy.clone(),
            )?);
        }

        thread::Builder::new()
            .name("pty-reaper".into())
            .spawn(move || {
                if let Err(err) = reaper.wait() {
                    tracing::error!(error = %err, "failed to wait for child processes");
                }
            })?;

        Ok(Self {
            workers,
            is_shutting_down: AtomicBool::default(),
            pty_create_timeout: config.pty_create_timeout,
        })
    }

    /// Assigns a new device to a worker thread. Creates the PTY on the worker
    /// and blocks briefly until the PTY ID is available.
    pub fn create_pty(
        self: &Arc<Self>,
        exec: (&str, &[String], &[(String, String)]),
        login: bool,
        size: (u16, u16),
        scrollback_size: u64,
        cell_size: (f32, f32),
    ) -> anyhow::Result<PtyHandle> {
        self.create_pty_in_dir(exec, login, size, scrollback_size, cell_size, None)
    }

    /// Assigns a new device to a worker thread, optionally starting the child
    /// shell in `cwd`.
    pub fn create_pty_in_dir(
        self: &Arc<Self>,
        exec: (&str, &[String], &[(String, String)]),
        login: bool,
        size: (u16, u16),
        scrollback_size: u64,
        cell_size: (f32, f32),
        cwd: Option<&str>,
    ) -> anyhow::Result<PtyHandle> {
        let (command, args, envs) = exec;
        let (cols, rows) = size;
        let (cell_width, cell_height) = cell_size;
        let thread_index = self.select_least_loaded_worker();
        let worker = &self.workers[thread_index];
        worker.pty_count.fetch_add(1, Ordering::Relaxed);
        let (reader, writer) = RingBuffer::new(BUFFER_SIZE).into_split();
        let result = Arc::new(AtomicU64::new(u64::MAX));
        let scrollback_source = Arc::new(RwLock::new(Arc::new(ScrollbackBuffer::new(
            cols as usize,
            rows as usize,
            64,
        ))));
        let extra_table_source: Arc<RwLock<Vec<CellExtra>>> = Arc::new(RwLock::new(Vec::new()));
        let process_info = Arc::new(PtyProcessInfo::default());

        let capacity = Self::scrollback_capacity(scrollback_size, cols as usize, rows as usize);

        let mut env_pairs: Vec<(Box<str>, Box<str>)> = envs
            .iter()
            .map(|(k, v)| (Box::<str>::from(k.as_str()), Box::<str>::from(v.as_str())))
            .collect();
        if let Some(dir) = cwd {
            if let Some((_, val)) = env_pairs.iter_mut().find(|(k, _)| k.as_ref() == "PWD") {
                *val = Box::<str>::from(dir);
            } else {
                env_pairs.push((Box::<str>::from("PWD"), Box::<str>::from(dir)));
            }
        }

        let req = PtyRequest::Create(CreateRequestPayload {
            command: command.into(),
            args: args
                .iter()
                .map(|s| Box::<str>::from(s.as_str()))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            envs: env_pairs.into_boxed_slice(),
            cwd: cwd.map(Box::<str>::from),
            login,
            cols,
            rows,
            reader,
            result: Arc::clone(&result),
            scrollback_capacity: capacity,
            scrollback_source: Arc::clone(&scrollback_source),
            extra_table_source: Arc::clone(&extra_table_source),
            cell_width,
            cell_height,
            process_info: Arc::clone(&process_info),
            parked_thread: thread::current(),
        });

        if !worker.queue.push(req) {
            worker.pty_count.fetch_sub(1, Ordering::Relaxed);
            return Err(anyhow::anyhow!("queue is full"));
        }

        worker.notify();

        let start = Instant::now();
        loop {
            let id = result.load(Ordering::Acquire);
            if id != PTY_CREATE_PENDING {
                if id == PTY_CREATE_ERROR {
                    worker.pty_count.fetch_sub(1, Ordering::Relaxed);
                    return Err(anyhow::anyhow!("failed to create pty device"));
                }

                return Ok(PtyHandle {
                    pty_id: PtyId(id),
                    thread_index,
                    waker: worker.waker(),
                    writer,
                    scrollback: scrollback_source,
                    extra_table: extra_table_source,
                    pool: Arc::clone(self),
                    process_info,
                    selection: Cell::new(Selection::new()),
                    is_selecting: Cell::new(false),
                    search: std::cell::RefCell::new(crate::term::pty::PaneSearchState::default()),
                    scroll_accum: Cell::new(0.0),
                    scroll_target: Cell::new(None),
                    closed: AtomicBool::new(false),
                });
            }

            let elapsed = start.elapsed();
            if elapsed > self.pty_create_timeout {
                worker.pty_count.fetch_sub(1, Ordering::Relaxed);
                return Err(anyhow::anyhow!("pty creation timeout"));
            }

            thread::park_timeout(self.pty_create_timeout - elapsed);
        }
    }

    /// Kills the child process group in a background thread so the GUI is
    /// never blocked, removes the PTY from tracking, and schedules a close
    /// on the worker thread so it can release the fd.
    pub fn close(&self, handle: &PtyHandle) -> anyhow::Result<()> {
        // Idempotent close: prevent double-decrementing pty_count or sending
        // duplicate Close requests if close() is called before Drop.
        if handle.closed.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        // Bounds check: workers may have been drained during shutdown.
        if handle.thread_index >= self.workers.len() {
            return Ok(());
        }
        let worker = &self.workers[handle.thread_index];
        worker.pty_count.fetch_sub(1, Ordering::Relaxed);
        let req = PtyRequest::Close(handle.pty_id);
        if !worker.queue.push(req) {
            if self.is_shutting_down.load(Ordering::Acquire) {
                // Queue full during shutdown — skip; the worker's post-loop
                // cleanup handles remaining contexts.
                return Ok(());
            }
            return Err(anyhow::anyhow!("queue is full"));
        }
        worker.notify();
        Ok(())
    }

    /// Schedules a resize operation on the worker thread.
    pub fn resize(&self, handle: &PtyHandle, cols: u16, rows: u16) -> anyhow::Result<()> {
        if handle.thread_index >= self.workers.len() {
            return Ok(());
        }
        let worker = &self.workers[handle.thread_index];
        let req = PtyRequest::Resize(ResizeRequestPayload {
            pty_id: handle.pty_id,
            cols,
            rows,
        });

        if !worker.queue.push(req) {
            return Err(anyhow::anyhow!("queue is full"));
        }

        worker.notify();
        Ok(())
    }

    /// Schedules an emulator-side clear (screen + scrollback) on the worker thread.
    pub fn clear(&self, handle: &PtyHandle) -> anyhow::Result<()> {
        if handle.thread_index >= self.workers.len() {
            return Ok(());
        }
        let worker = &self.workers[handle.thread_index];
        if !worker.queue.push(PtyRequest::Clear(handle.pty_id)) {
            return Err(anyhow::anyhow!("queue is full"));
        }
        worker.notify();
        Ok(())
    }

    /// Schedules a hard terminal reset on the worker thread.
    pub fn reset(&self, handle: &PtyHandle) -> anyhow::Result<()> {
        if handle.thread_index >= self.workers.len() {
            return Ok(());
        }
        let worker = &self.workers[handle.thread_index];
        if !worker.queue.push(PtyRequest::Reset(handle.pty_id)) {
            return Err(anyhow::anyhow!("queue is full"));
        }
        worker.notify();
        Ok(())
    }

    /// Schedules asynchronous history (and optional Kitty graphics) preloading
    /// for a PTY on its worker thread.
    pub fn preload_history(
        &self,
        thread_index: usize,
        pty_id: PtyId,
        lines: Vec<String>,
        kitty_images: Option<crate::term::vte::state::KittyFrameData>,
        done: Arc<std::sync::atomic::AtomicBool>,
    ) -> anyhow::Result<()> {
        if thread_index >= self.workers.len() {
            done.store(true, std::sync::atomic::Ordering::Release);
            return Ok(());
        }
        let worker = &self.workers[thread_index];
        if !worker.queue.push(PtyRequest::PreloadHistory(
            crate::term::pty::PreloadHistoryPayload {
                pty_id,
                lines,
                kitty_images,
                done: Arc::clone(&done),
            },
        )) {
            done.store(true, std::sync::atomic::Ordering::Release);
            return Err(anyhow::anyhow!("queue is full"));
        }
        worker.notify();
        Ok(())
    }

    /// Computes scrollback row capacity from the configured byte budget.
    fn scrollback_capacity(scrollback_size: u64, cols: usize, rows: usize) -> usize {
        let row_bytes = ScrollbackBuffer::row_bytes(cols);
        if row_bytes == 0 {
            return rows;
        }
        (scrollback_size as usize / row_bytes).max(rows)
    }

    /// Selects the worker with the fewest currently assigned PTYs.
    fn select_least_loaded_worker(&self) -> usize {
        self.workers
            .iter()
            .enumerate()
            .min_by_key(|(_, w)| w.pty_count.load(Ordering::Relaxed))
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    /// Signals all workers to shut down gracefully.
    ///
    /// PtyHandle::drop already spawns background kills and sends Close
    /// requests, so this method only needs to tell workers to exit and
    /// join them.  Background-kill threads are intentionally not joined
    /// here — the OS will reap orphans when the process exits.
    pub fn shutdown(&mut self) {
        if self.is_shutting_down.swap(true, Ordering::Release) {
            return;
        }

        thread::scope(|s| {
            for worker in self.workers.drain(..) {
                s.spawn(move || {
                    worker.shutdown();
                });
            }
        });
    }
}

impl Drop for ThreadPool {
    fn drop(&mut self) {
        self.shutdown();
    }
}
