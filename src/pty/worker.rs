use crate::{
    collections::Queue,
    pty::{PTY_CREATE_ERROR, PtyContext, PtyRequest},
};
use navix_pty::{EventLoop, PtyHandler, PtyId, ShellIntegration, Termination};
use navix_vte::{Handler, NoopHandler, parser::ParserState};
use rustc_hash::FxHashMap;
use std::{
    os::fd::{AsRawFd, OwnedFd, RawFd},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

/// Bridges [`navix_pty::Handler`] callbacks to per-device VT parser state.
struct PtyWorker<'a, H>
where
    H: Handler,
{
    devices: &'a mut FxHashMap<PtyId, PtyContext>,
    vt: &'a mut H,
}

#[derive(Debug)]
pub struct PtyWorkerHandle {
    /// Write end of the wake pipe (owned by pool, shared as RawFd with panes).
    pub wake_tx: OwnedFd,
    /// Lock-free request queue for this worker.
    pub queue: Arc<Queue<PtyRequest>>,
    /// Set to true to signal the worker to shut down gracefully.
    pub exit: Arc<AtomicBool>,
    /// Worker thread handle (Some until joined on shutdown).
    pub thread: JoinHandle<()>,
}

/// Entry point for a PTY worker thread.
///
/// Owns the [`EventLoop`] and all PTY FDs. Handles VT parsing, input
/// forwarding, and device lifecycle via commands from the GUI thread.
pub fn pty_worker_main(
    mut event_loop: EventLoop,
    wake_rx: OwnedFd,
    queue: Arc<Queue<PtyRequest>>,
    exit: Arc<AtomicBool>,
) -> anyhow::Result<()> {
    let wake_fd = wake_rx.as_raw_fd();
    event_loop.register(wake_fd)?;

    let mut devices = FxHashMap::default();
    let mut vt = NoopHandler;

    loop {
        {
            let mut worker = PtyWorker {
                devices: &mut devices,
                vt: &mut vt,
            };
            if let Err(err) = event_loop.poll(&mut worker) {
                tracing::error!(error = %err, "failed to poll event loop");
            }
        }

        discard(wake_fd);

        while let Some(cmd) = queue.pop() {
            match cmd {
                PtyRequest::Create {
                    command,
                    args,
                    envs,
                    login,
                    cols,
                    rows,
                    integration,
                    reader,
                    result,
                } => {
                    let args_slice: Vec<&str> = args.iter().map(|s| s.as_ref()).collect();
                    let envs_slice: Vec<(&str, &str)> =
                        envs.iter().map(|(k, v)| (k.as_ref(), v.as_ref())).collect();
                    match event_loop.create_pty(
                        &command,
                        &args_slice,
                        &envs_slice,
                        login,
                        cols,
                        rows,
                    ) {
                        Ok(pty_id) => {
                            if let Err(err) = ShellIntegration::inject_post_creation_payload(
                                &mut event_loop,
                                pty_id,
                            ) {
                                tracing::error!(error = %err, "failed to inject pty post creation payload");
                            }

                            if !integration.is_empty()
                                && let Err(err) = event_loop.write(pty_id, integration.as_bytes())
                            {
                                tracing::error!(error = %err, "failed to inject shell integration script");
                            }

                            result.store(pty_id.0, Ordering::Release);
                            devices.insert(
                                pty_id,
                                PtyContext {
                                    parser_state: ParserState::default(),
                                    reader,
                                },
                            );
                        }
                        Err(err) => {
                            tracing::error!(error = %err, "failed to create pty");
                            result.store(PTY_CREATE_ERROR, Ordering::Release);
                        }
                    }
                }
                PtyRequest::Close { pty_id } => {
                    if let Some(ctx) = devices.get_mut(&pty_id) {
                        let mut buf = [0u8; 4096];
                        while let n = ctx.reader.read(&mut buf)
                            && n > 0
                        {
                            if let Err(err) = event_loop.write(pty_id, &buf[..n]) {
                                tracing::error!(error = %err, "failed to write to event loop");
                            }
                        }
                    }
                    if let Err(err) = event_loop.close(pty_id) {
                        tracing::error!(id = pty_id.0, error = %err, "failed to close pty");
                    }
                    devices.remove(&pty_id);
                }
                PtyRequest::Resize { pty_id, cols, rows } => {
                    if let Err(err) = event_loop.resize(pty_id, cols, rows) {
                        tracing::error!(id = pty_id.0, error = %err, cols, rows, "failed to resize pty");
                    }
                }
            }
        }

        let mut buf = [0u8; 4096];
        for (&pty_id, ctx) in devices.iter_mut() {
            while let n = ctx.reader.read(&mut buf)
                && n > 0
            {
                if let Err(err) = event_loop.write(pty_id, &buf[..n]) {
                    tracing::error!(id = pty_id.0, error = %err, "failed to write to pty");
                    break;
                }
            }
        }

        if exit.load(Ordering::Acquire) {
            for pty_id in devices.keys().copied().collect::<Vec<_>>() {
                if let Err(err) = event_loop.close(pty_id) {
                    tracing::error!(id = pty_id.0, error = %err, "failed to close pty on exit");
                }
            }
            devices.clear();
            break;
        }
    }

    Ok(event_loop.deregister(wake_fd)?)
}

fn discard(fd: RawFd) {
    let mut buf = [0u8; 64];
    while let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) }
        && n > 0
    {}
}

impl<H> PtyHandler for PtyWorker<'_, H>
where
    H: Handler,
{
    fn output(&mut self, id: PtyId, data: &[u8]) {
        if let Some(ctx) = self.devices.get_mut(&id) {
            ctx.parser_state = navix_vte::parse(&ctx.parser_state, data, self.vt);
        }
    }

    fn exit(&mut self, _id: PtyId, _termination: Termination) {}
}
