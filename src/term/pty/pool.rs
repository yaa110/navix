use std::{
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    thread,
};

use navix_pty::{Error, EventLoop, EventLoopConfig, PtyId};

use crate::{
    collections::{Queue, RingBuffer},
    term::{
        ScrollbackBuffer,
        pty::{PtyHandle, PtyRequest, PtyWorkerHandle, worker},
    },
};

const BUFFER_SIZE: usize = 1024 * 1024;
const QUEUE_CAPACITY: usize = 256;
pub const PTY_CREATE_PENDING: u64 = u64::MAX;
pub const PTY_CREATE_ERROR: u64 = u64::MAX - 1;

/// Manages a pool of worker threads, each running a single PTY event loop.
///
/// Each thread exclusively owns its [`EventLoop`] and all PTY FDs. The GUI
/// thread communicates with workers via lock-free SPSC queues and a per-thread
/// wake pipe.
#[derive(Debug)]
pub struct ThreadPool {
    /// Worker handles indexed by thread index.
    workers: Vec<PtyWorkerHandle>,
    /// Round-robin counter for pane assignment.
    next: AtomicUsize,
    shutdown: AtomicBool,
}

impl ThreadPool {
    /// Creates a new thread pool with `num_threads` workers, each running an
    /// independent PTY event loop.
    pub fn new(mut num_threads: usize, config: EventLoopConfig) -> anyhow::Result<Self> {
        let config = Arc::new(config);
        if num_threads == 0 {
            num_threads = thread::available_parallelism()
                .map(|cpus| cpus.get())
                .unwrap_or_else(|_| num_cpus::get());
        }

        let mut workers = Vec::with_capacity(num_threads);
        for thread_index in 0..num_threads {
            let (wake_rx, wake_tx) = Self::create_wake_pipe()?;
            let event_loop = EventLoop::new(config.clone())?;

            let queue = Arc::new(Queue::new(QUEUE_CAPACITY));
            let exit = Arc::new(AtomicBool::default());

            let queue_c = queue.clone();
            let exit_c = exit.clone();
            let thread = thread::Builder::new()
                .name(format!("pty-worker-{thread_index}"))
                .spawn(move || {
                    worker::pty_worker_main(event_loop, wake_rx, queue_c, exit_c)
                        .map_err(|err| {
                            tracing::error!(error = %err, "failed to run worker");
                        })
                        .unwrap()
                })?;

            workers.push(PtyWorkerHandle {
                wake_tx,
                queue,
                exit,
                thread,
            });
        }

        Ok(Self {
            workers,
            next: AtomicUsize::default(),
            shutdown: AtomicBool::default(),
        })
    }

    /// Assigns a new device to a worker thread. Creates the PTY on the worker
    /// and blocks briefly until the PTY ID is available.
    #[allow(clippy::too_many_arguments)]
    pub fn create_pty(
        &self,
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
        let thread_index = self.next.fetch_add(1, Ordering::Relaxed) % self.workers.len();
        let worker = &self.workers[thread_index];
        let (reader, writer) = RingBuffer::new(BUFFER_SIZE).into_split();
        let result = Arc::new(AtomicU64::new(u64::MAX));

        let capacity = Self::scrollback_capacity(scrollback_size, cols as usize, rows as usize);

        let req = PtyRequest::Create {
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
            result: result.clone(),
            scrollback_capacity: capacity,
            cell_width,
            cell_height,
        };

        if !worker.queue.push(req) {
            return Err(anyhow::anyhow!("queue is full"));
        }

        Self::wake_thread(worker.wake_tx.as_raw_fd());

        let timeout = std::time::Duration::from_millis(100);
        let start = std::time::Instant::now();
        let mut retries = 0;

        loop {
            let id = result.load(Ordering::Acquire);
            if id != PTY_CREATE_PENDING {
                if id == PTY_CREATE_ERROR {
                    return Err(anyhow::anyhow!("failed to create pty device"));
                }

                return Ok(PtyHandle {
                    pty_id: PtyId(id),
                    thread_index,
                    wake_fd: worker.wake_tx.as_raw_fd(),
                    writer,
                });
            }

            if start.elapsed() > timeout {
                return Err(anyhow::anyhow!("pty creation timeout"));
            }

            if retries < 100 {
                std::hint::spin_loop();
            } else {
                std::thread::yield_now();
            }
            retries += 1;
        }
    }

    /// Schedules a device-closure on the worker thread. The PTY will be cleaned
    /// up on the next poll cycle.
    pub fn close(&self, handle: &PtyHandle) -> anyhow::Result<()> {
        let worker = &self.workers[handle.thread_index];
        let req = PtyRequest::Close {
            pty_id: handle.pty_id,
        };

        if !worker.queue.push(req) {
            return Err(anyhow::anyhow!("queue is full"));
        }

        Self::wake_thread(worker.wake_tx.as_raw_fd());
        Ok(())
    }

    /// Schedules a resize operation on the worker thread.
    pub fn resize(&self, handle: &PtyHandle, cols: u16, rows: u16) -> anyhow::Result<()> {
        let worker = &self.workers[handle.thread_index];
        let req = PtyRequest::Resize {
            pty_id: handle.pty_id,
            cols,
            rows,
        };

        if !worker.queue.push(req) {
            return Err(anyhow::anyhow!("queue is full"));
        }

        Self::wake_thread(worker.wake_tx.as_raw_fd());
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

    /// Signals all workers to shut down gracefully (drain writes, close all
    /// PTYs, join threads).
    pub fn shutdown(&mut self) {
        if self.shutdown.swap(true, Ordering::Release) {
            return;
        }

        for worker in &self.workers {
            worker.exit.store(true, Ordering::Release);
            Self::wake_thread(worker.wake_tx.as_raw_fd());
        }
        for worker in self.workers.drain(..) {
            let _ = worker.thread.join();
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

    /// Writes 1 byte to the wake pipe to unblock the worker thread from poll().
    fn wake_thread(fd: RawFd) {
        let buf = [1u8; 1];
        let result = unsafe { libc::write(fd, buf.as_ptr() as *const libc::c_void, 1) };
        if result < 0 {
            tracing::error!(fd, "wake thread write failed");
        }
    }
}

impl Drop for ThreadPool {
    fn drop(&mut self) {
        self.shutdown();
    }
}
