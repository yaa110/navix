use std::{
    fs, io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use crate::{
    cmd::Terminal,
    manifest::{Config, Spec as _},
    quick_terminal::{
        controller::handle_ipc_request,
        events::QuickEventQueue,
        ipc::{self, IpcResponse, SingleInstanceGuard},
        paths::quick_paths,
    },
};

/// Entry point for `navix quick-terminal`.
///
/// Refuses to start a GUI event loop when Quick Terminal is disabled, when
/// another helper already owns the instance lock, or when config is invalid.
pub fn run_helper(config_path: String) -> anyhow::Result<()> {
    let conf = Config::new(&config_path)?;
    if !conf.quick_terminal.enabled {
        return Ok(());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    crate::quick_terminal::platform::configure_process()?;

    let paths = quick_paths()
        .ok_or_else(|| anyhow::anyhow!("unable to resolve quick terminal data directory"))?;
    paths.ensure_root()?;
    let Some(guard) = SingleInstanceGuard::acquire(&paths.lock)? else {
        return Ok(());
    };
    let listener = ipc::bind_socket(&paths.socket)?;
    let events = QuickEventQueue::new();
    #[cfg(target_os = "linux")]
    if let Some(warning) = crate::quick_terminal::platform::runtime_warning() {
        tracing::warn!("{warning}");
        events.set_hotkey_error(Some(warning));
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let hotkey_registration = if matches!(
        conf.quick_terminal.shortcut.key,
        winit::keyboard::KeyCode::Unidentified
    ) {
        None
    } else {
        match crate::quick_terminal::platform::register_hotkey(
            conf.quick_terminal.shortcut.clone(),
            Arc::new(events.clone()),
        ) {
            Ok(registration) => Some(registration),
            Err(err) => {
                tracing::warn!(error = %err, "failed to register quick terminal global shortcut");
                events.set_hotkey_error(Some(err.to_string()));
                None
            },
        }
    };
    let cleanup = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));
    let listener_thread = spawn_listener(
        listener,
        events.clone(),
        Arc::clone(&cleanup),
        Arc::clone(&stop),
    )?;

    let result = Terminal::run_quick_with_events(config_path, events);
    stop.store(true, Ordering::Release);
    let _ = listener_thread.join();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    drop(hotkey_registration);
    let _ = fs::remove_file(&paths.socket);
    drop(guard);
    if cleanup.load(Ordering::Acquire) {
        let _ = paths.remove_all();
    }
    result
}

fn spawn_listener(
    listener: std::os::unix::net::UnixListener,
    events: QuickEventQueue,
    cleanup: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) -> anyhow::Result<thread::JoinHandle<()>> {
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
                        tracing::warn!(error = %err, "quick terminal IPC listener stopped");
                        break;
                    },
                }
            }
        })?)
}
