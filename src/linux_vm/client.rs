use std::{
    collections::VecDeque,
    env, fs,
    os::unix::net::UnixStream,
    process::{Command, Stdio},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use winit::event_loop::EventLoopProxy;

use crate::{
    linux_vm::{
        paths::VmPaths,
        protocol::{
            DaemonRequest, DaemonResponse, MountEntrySpec, VmPhase, VmStatus, read_json, write_json,
        },
    },
    manifest::{LinuxMachine, expand_tilde},
};

/// Deferred GUI events emitted by background Linux VM worker threads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinuxVmEvent {
    ErrorToast(String),
    KeepRunningFailed(String),
    RestartLinuxTabs { conf_path: String },
}

static PENDING_EVENTS: OnceLock<Mutex<VecDeque<LinuxVmEvent>>> = OnceLock::new();
static VM_OP_GEN: AtomicU64 = AtomicU64::new(0);

fn pending_events() -> &'static Mutex<VecDeque<LinuxVmEvent>> {
    PENDING_EVENTS.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn push_event(event: LinuxVmEvent, proxy: &EventLoopProxy) {
    pending_events()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push_back(event);
    proxy.wake_up();
}

/// Pops the next deferred Linux VM event for the GUI thread.
pub fn take_pending_event() -> Option<LinuxVmEvent> {
    pending_events()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .pop_front()
}

/// Advances the background operation generation, cancelling older VM monitor tasks.
pub fn bump_generation() -> u64 {
    VM_OP_GEN.fetch_add(1, Ordering::AcqRel) + 1
}

/// Returns true if a Linux VM daemon is currently listening and responding to `Status`.
pub fn is_daemon_reachable(paths: &VmPaths) -> bool {
    query_status(paths).is_ok()
}

pub fn query_status(paths: &VmPaths) -> Result<VmStatus> {
    let mut stream = UnixStream::connect(&paths.socket_path)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    write_json(&mut stream, &DaemonRequest::Status)?;
    let resp: DaemonResponse = read_json(&mut stream)?;
    resp.status
        .ok_or_else(|| anyhow::anyhow!("daemon returned empty status"))
}

/// Ensures the single per-app Linux VM daemon is running and listening.
/// If a stale or unreachable daemon process exists, kills it first.
pub fn ensure_daemon_running(conf_path: &str, lm: &LinuxMachine) -> Result<VmPaths> {
    let paths = VmPaths::new(lm.resolved_storage_path());
    if is_daemon_reachable(&paths) {
        return Ok(paths);
    }

    cleanup_leaked_vm(&paths);

    let exe = env::current_exe().context("failed to resolve navix executable path")?;
    let mut cmd = Command::new(exe);
    cmd.args([
        "linux-vm-daemon",
        "--config",
        conf_path,
        "--parent-pid",
        &std::process::id().to_string(),
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());

    cmd.spawn().context("failed to launch Linux VM daemon")?;

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if is_daemon_reachable(&paths) {
            return Ok(paths);
        }
        thread::sleep(Duration::from_millis(50));
    }

    bail!("timed out waiting for Linux VM daemon to initialize")
}

/// Gracefully shuts down the running Linux VM (with forced fallback on timeout).
pub fn shutdown_vm(paths: &VmPaths) {
    if let Ok(mut stream) = UnixStream::connect(&paths.socket_path) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let _ = write_json(&mut stream, &DaemonRequest::Shutdown);
        let _: Result<DaemonResponse> = read_json(&mut stream);
    }

    let pid = read_daemon_pid(paths);
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        let alive = pid.is_some_and(pid_is_alive);
        if !alive && !paths.socket_path.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(80));
    }

    cleanup_leaked_vm(paths);
}

/// Sends a fast, non-blocking shutdown request during process exit. The daemon's
/// `kqueue` parent-exit watcher guarantees termination even if the parent exits
/// immediately afterward.
pub fn request_shutdown_fast(paths: &VmPaths) {
    if let Ok(mut stream) = UnixStream::connect(&paths.socket_path) {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
        let _ = write_json(&mut stream, &DaemonRequest::Shutdown);
        let _: Result<DaemonResponse> = read_json(&mut stream);
    }
}

/// Kills any leftover/leaked VM daemon process and cleans up stale runtime files.
pub fn cleanup_leaked_vm(paths: &VmPaths) {
    if let Some(pid) = read_daemon_pid(paths)
        && pid != std::process::id()
        && pid_is_alive(pid)
    {
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && pid_is_alive(pid) {
            thread::sleep(Duration::from_millis(50));
        }
        if pid_is_alive(pid) {
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGKILL);
            }
        }
    }
    let _ = fs::remove_file(&paths.socket_path);
    let _ = fs::remove_file(&paths.pid_path);
}

/// Spawns a background thread to clean up any leaked VM without blocking the UI.
pub fn spawn_cleanup_leaked_vm(paths: VmPaths) {
    let _ = thread::Builder::new()
        .name("linux-vm-cleanup".to_owned())
        .spawn(move || cleanup_leaked_vm(&paths));
}

/// Spawns a background thread to shut down the running VM without blocking the UI.
pub fn spawn_shutdown_vm(paths: VmPaths) {
    bump_generation();
    let _ = thread::Builder::new()
        .name("linux-vm-shutdown".to_owned())
        .spawn(move || shutdown_vm(&paths));
}

/// Spawns a background thread to ensure the VM daemon is running (for restored tabs).
pub fn spawn_ensure_daemon(conf_path: String, lm: LinuxMachine) {
    let _ = thread::Builder::new()
        .name("linux-vm-ensure".to_owned())
        .spawn(move || {
            let _ = ensure_daemon_running(&conf_path, &lm);
        });
}

/// Starts the VM in a background thread for `keep_running: true` and monitors
/// startup until Ready or Error. On error, disables `keep_running` via GUI event.
pub fn spawn_start_keep_running(
    conf_path: String,
    lm: LinuxMachine,
    has_linux_tabs: bool,
    proxy: EventLoopProxy,
) {
    let gen_id = bump_generation();
    let _ = thread::Builder::new()
        .name("linux-vm-keep-running".to_owned())
        .spawn(move || {
            let paths = match ensure_daemon_running(&conf_path, &lm) {
                Ok(p) => p,
                Err(err) => {
                    if VM_OP_GEN.load(Ordering::Acquire) == gen_id {
                        push_event(LinuxVmEvent::KeepRunningFailed(format!("{err:#}")), &proxy);
                    }
                    return;
                },
            };
            monitor_keep_running_boot(&paths, gen_id, has_linux_tabs, &proxy);
        });
}

/// Kills the previous VM first, starts the new VM for the updated Linux image,
/// and notifies the GUI to reconnect all active Linux tabs and panes — entirely
/// off the UI thread.
pub fn spawn_restart_for_image_change(
    conf_path: String,
    old_paths: VmPaths,
    next_lm: LinuxMachine,
    has_linux_tabs: bool,
    proxy: EventLoopProxy,
) {
    let gen_id = bump_generation();
    let _ = thread::Builder::new()
        .name("linux-vm-restart".to_owned())
        .spawn(move || {
            shutdown_vm(&old_paths);
            if VM_OP_GEN.load(Ordering::Acquire) != gen_id {
                return;
            }
            if !has_linux_tabs && !next_lm.keep_running {
                return;
            }

            let start_res = ensure_daemon_running(&conf_path, &next_lm);
            if VM_OP_GEN.load(Ordering::Acquire) != gen_id {
                return;
            }

            if has_linux_tabs {
                push_event(
                    LinuxVmEvent::RestartLinuxTabs {
                        conf_path: conf_path.clone(),
                    },
                    &proxy,
                );
            }

            match start_res {
                Ok(paths) => {
                    if next_lm.keep_running {
                        monitor_keep_running_boot(&paths, gen_id, has_linux_tabs, &proxy);
                    }
                },
                Err(err) => {
                    if next_lm.keep_running {
                        push_event(LinuxVmEvent::KeepRunningFailed(format!("{err:#}")), &proxy);
                    } else if !has_linux_tabs {
                        push_event(
                            LinuxVmEvent::ErrorToast(format!("Linux VM failed: {err:#}")),
                            &proxy,
                        );
                    }
                },
            }
        });
}

/// Pushes updated mounts live to the running VM on a background thread and reports
/// any mount errors back to the GUI as a non-fatal error toast.
pub fn spawn_sync_mounts(lm: LinuxMachine, proxy: EventLoopProxy) {
    let _ = thread::Builder::new()
        .name("linux-vm-mount-sync".to_owned())
        .spawn(move || match sync_mounts(&lm) {
            Ok(errs) if !errs.is_empty() => {
                push_event(
                    LinuxVmEvent::ErrorToast(format!("Linux mount error: {}", errs.join("; "))),
                    &proxy,
                );
            },
            Err(err) => {
                push_event(
                    LinuxVmEvent::ErrorToast(format!("Linux mount error: {err:#}")),
                    &proxy,
                );
            },
            Ok(_) => {},
        });
}

fn monitor_keep_running_boot(
    paths: &VmPaths,
    gen_id: u64,
    has_linux_tabs: bool,
    proxy: &EventLoopProxy,
) {
    loop {
        if VM_OP_GEN.load(Ordering::Acquire) != gen_id {
            return;
        }
        match query_status(paths) {
            Ok(status) => match status.state {
                VmPhase::Ready => return,
                VmPhase::Error => {
                    let detail = status.error.unwrap_or(status.message);
                    if !has_linux_tabs {
                        shutdown_vm(paths);
                    }
                    if VM_OP_GEN.load(Ordering::Acquire) == gen_id {
                        push_event(LinuxVmEvent::KeepRunningFailed(detail), proxy);
                    }
                    return;
                },
                VmPhase::Stopping => return,
                VmPhase::Preparing
                | VmPhase::Downloading
                | VmPhase::Verifying
                | VmPhase::Converting
                | VmPhase::Booting => {},
            },
            Err(err) => {
                if !has_linux_tabs {
                    cleanup_leaked_vm(paths);
                }
                if VM_OP_GEN.load(Ordering::Acquire) == gen_id {
                    push_event(
                        LinuxVmEvent::KeepRunningFailed(format!("daemon unavailable: {err:#}")),
                        proxy,
                    );
                }
                return;
            },
        }
        thread::sleep(Duration::from_millis(300));
    }
}

/// Pushes updated host mounts live to the running VM; returns any per-mount errors.
pub fn sync_mounts(lm: &LinuxMachine) -> Result<Vec<String>> {
    let paths = VmPaths::new(lm.resolved_storage_path());
    if !paths.socket_path.exists() {
        return Ok(Vec::new());
    }
    let mut stream = match UnixStream::connect(&paths.socket_path) {
        Ok(s) => s,
        Err(_) => return Ok(Vec::new()),
    };
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mounts: Vec<MountEntrySpec> = lm
        .mounts
        .iter()
        .filter(|m| !m.host.trim().is_empty() && !m.guest.trim().is_empty())
        .map(|m| MountEntrySpec {
            host: expand_tilde(m.host.trim()).to_string_lossy().into_owned(),
            guest: m.guest.trim().to_owned(),
            read_only: m.mode.is_read_only(),
        })
        .collect();
    write_json(&mut stream, &DaemonRequest::SyncMounts { mounts })?;
    let resp: DaemonResponse = read_json(&mut stream)?;
    if !resp.ok {
        bail!(resp.error.unwrap_or_else(|| "mount sync failed".to_owned()));
    }
    Ok(resp.mount_errors)
}

fn read_daemon_pid(paths: &VmPaths) -> Option<u32> {
    fs::read_to_string(&paths.pid_path)
        .ok()?
        .trim()
        .parse::<u32>()
        .ok()
}

fn pid_is_alive(pid: u32) -> bool {
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    rc == 0 || unsafe { *libc::__error() } == libc::EPERM
}
