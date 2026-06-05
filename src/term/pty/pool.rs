use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use zepix_pty::{EventLoopConfig, PtyId, Reaper};

use crate::{
    collections::RingBuffer,
    term::{
        ScrollbackBuffer,
        pty::{CreateRequestPayload, PtyHandle, PtyRequest, ResizeRequestPayload, Worker},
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
    next_worker_id: AtomicUsize,
    is_shutting_down: AtomicBool,
    pty_create_timeout: Duration,
}

impl ThreadPool {
    /// Creates a new thread pool with `num_threads` workers, each running an
    /// independent PTY event loop.
    pub fn new(mut num_threads: usize, config: EventLoopConfig) -> anyhow::Result<Self> {
        let config = Arc::new(config);
        let reaper = Arc::new(Reaper::default());
        let next_pty_id = Arc::new(AtomicU64::new(0));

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
            next_worker_id: AtomicUsize::default(),
            is_shutting_down: AtomicBool::default(),
            pty_create_timeout: config.pty_create_timeout,
        })
    }

    /// Assigns a new device to a worker thread. Creates the PTY on the worker
    /// and blocks briefly until the PTY ID is available.
    pub fn create_pty(
        self: &Arc<Self>,
        command: &str,
        args: &[String],
        envs: &[(String, String)],
        login: bool,
        cols: u16,
        rows: u16,
        integration: &str,
        scrollback_size: u64,
        cell_width: f32,
        cell_height: f32,
    ) -> anyhow::Result<PtyHandle> {
        let thread_index = self.next_worker_id.fetch_add(1, Ordering::Relaxed) % self.workers.len();
        let worker = &self.workers[thread_index];
        let (reader, writer) = RingBuffer::new(BUFFER_SIZE).into_split();
        let result = Arc::new(AtomicU64::new(u64::MAX));
        let scrollback = Arc::new(OnceLock::new());

        let capacity = Self::scrollback_capacity(scrollback_size, cols as usize, rows as usize);

        let req = PtyRequest::Create(CreateRequestPayload {
            command: command.into(),
            args: args
                .iter()
                .map(|s| Box::<str>::from(s.as_str()))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            envs: envs
                .iter()
                .map(|(k, v)| (Box::<str>::from(k.as_str()), Box::<str>::from(v.as_str())))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            login,
            cols,
            rows,
            integration: integration.into(),
            reader,
            result: Arc::clone(&result),
            scrollback_capacity: capacity,
            scrollback: Arc::clone(&scrollback),
            cell_width,
            cell_height,
            parked_thread: thread::current(),
        });

        if !worker.queue.push(req) {
            return Err(anyhow::anyhow!("queue is full"));
        }

        worker.notify();

        let start = Instant::now();
        loop {
            let id = result.load(Ordering::Acquire);
            if id != PTY_CREATE_PENDING {
                if id == PTY_CREATE_ERROR {
                    return Err(anyhow::anyhow!("failed to create pty device"));
                }

                return Ok(PtyHandle {
                    pty_id: PtyId(id),
                    thread_index,
                    waker: worker.waker(),
                    writer,
                    scrollback: Arc::clone(unsafe { scrollback.get().unwrap_unchecked() }),
                    pool: Arc::clone(self),
                });
            }

            let elapsed = start.elapsed();
            if elapsed > self.pty_create_timeout {
                return Err(anyhow::anyhow!("pty creation timeout"));
            }

            thread::park_timeout(self.pty_create_timeout - elapsed);
        }
    }

    /// Kills the child process group in a background thread so the GUI is
    /// never blocked, removes the PTY from tracking, and schedules a close
    /// on the worker thread so it can release the fd.
    pub fn close(&self, handle: &PtyHandle) -> anyhow::Result<()> {
        if self.is_shutting_down.load(Ordering::Acquire) {
            // Workers will tear down their PTYs on exit. Avoid pushing onto
            // a queue we are about to drain.
            return Ok(());
        }

        let worker = &self.workers[handle.thread_index];
        let req = PtyRequest::Close(handle.pty_id);
        if !worker.queue.push(req) {
            return Err(anyhow::anyhow!("queue is full"));
        }
        worker.notify();
        Ok(())
    }

    /// Schedules a resize operation on the worker thread.
    pub fn resize(&self, handle: &PtyHandle, cols: u16, rows: u16) -> anyhow::Result<()> {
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

    /// Computes scrollback row capacity from the configured byte budget.
    fn scrollback_capacity(scrollback_size: u64, cols: usize, rows: usize) -> usize {
        let row_bytes = ScrollbackBuffer::row_bytes(cols);
        if row_bytes == 0 {
            return rows;
        }
        (scrollback_size as usize / row_bytes).max(rows)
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
