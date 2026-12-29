use std::{
    env, fs, io,
    os::unix::net::UnixListener,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use anyhow::{Result, anyhow};
use tracing::warn;

use crate::{
    cmd::Terminal,
    gui::session,
    manifest::{Config, Spec as _},
    quick_terminal::{
        autostart,
        controller::handle_ipc_request,
        events::QuickEventQueue,
        ipc::{self, IpcResponse, SingleInstanceGuard},
        paths::quick_paths,
        platform,
    },
};

/// Entry point for `navix quick-terminal`.
///
/// Refuses to start a GUI event loop when Quick Terminal is disabled, when
/// another helper already owns the instance lock, or when config is invalid.
pub fn run_helper(config_path: String) -> Result<()> {
    let conf = Config::new(&config_path)?;
    if !conf.quick_terminal.enabled {
        // A stale login item can still launch this helper once after the
        // feature was disabled. Remove that entry and any leftover runtime
        // state so it cannot stay registered as a background job.
        if autostart::uninstall_if_config(std::path::Path::new(&config_path)).unwrap_or(false)
            && let Some(paths) = quick_paths()
        {
            let _ = paths.remove_all();
        }
        return Ok(());
    }

    let paths =
        quick_paths().ok_or_else(|| anyhow!("unable to resolve quick terminal data directory"))?;
    paths.ensure_root()?;
    let Some(guard) = SingleInstanceGuard::acquire(&paths.lock)? else {
        return Ok(());
    };
    // Only the single instance that owns the lock may initialize AppKit; a
    // racing duplicate helper must exit before registering with the Dock.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    platform::configure_process()?;
    let listener = ipc::bind_socket(&paths.socket)?;
    let events = QuickEventQueue::new();
    events.set_helper_build_id(
        env::current_exe()
            .ok()
            .and_then(|exe| ipc::executable_build_id(&exe)),
    );
    #[cfg(target_os = "linux")]
    if let Some(warning) = platform::runtime_warning() {
        warn!("{warning}");
        events.set_hotkey_error(Some(warning));
    }
    let cleanup = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));
    let listener_thread = spawn_listener(
        listener,
        events.clone(),
        Arc::clone(&cleanup),
        Arc::clone(&stop),
    )?;

    let result = Terminal::run_quick_with_events(config_path, events.clone());
    stop.store(true, Ordering::Release);
    let _ = listener_thread.join();
    let _ = fs::remove_file(&paths.socket);
    drop(guard);
    let _ = session::flush_session_saver(Duration::from_secs(1));
    if cleanup.load(Ordering::Acquire) || events.is_cleanup_requested() {
        let _ = autostart::uninstall();
        let _ = paths.remove_all();
    }
    result
}

fn spawn_listener(
    listener: UnixListener,
    events: QuickEventQueue,
    cleanup: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) -> Result<thread::JoinHandle<()>> {
    listener.set_nonblocking(true)?;
    Ok(thread::Builder::new()
        .name("navix-quick-ipc".to_owned())
        .spawn(move || {
            while !stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                        let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                        let current_uid = unsafe { libc::getuid() };
                        if !ipc::peer_uid(&stream).is_ok_and(|uid| uid == current_uid) {
                            let _ = ipc::write_response(
                                &mut stream,
                                &IpcResponse::error("unauthorized IPC peer"),
                            );
                            continue;
                        }
                        let response = match ipc::read_request(&mut stream) {
                            Ok(request) => handle_ipc_request(request, &events, &cleanup),
                            Err(err) => IpcResponse::error(format!("invalid IPC request: {err}")),
                        };
                        let _ = ipc::write_response(&mut stream, &response);
                    },
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(15));
                    },
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => {},
                    Err(err) => {
                        warn!(error = %err, "quick terminal IPC listener stopped");
                        break;
                    },
                }
            }
        })?)
}
