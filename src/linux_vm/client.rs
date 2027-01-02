use std::{
    collections::VecDeque,
    env,
    fs::{self, File, OpenOptions},
    os::{
        fd::AsRawFd,
        unix::{
            net::{UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use tracing::{error, warn};
use winit::event_loop::EventLoopProxy;

use crate::{
    linux_vm::{
        paths::{
            VmPaths, delete_all_images_and_state, ensure_private_dir, restrict_socket_permissions,
        },
        protocol::{
            DaemonRequest, DaemonResponse, GuiControlRequest, GuiControlResponse, MountEntrySpec,
            VmPhase, VmStatus, read_json, write_json,
        },
    },
    manifest::{LinuxMachine, expand_tilde},
};

/// Deferred GUI events emitted by background Linux VM worker threads or the
/// main-terminal GUI control socket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinuxVmEvent {
    Toast(String),
    DockerFailed(String),
    DisableDockerConfig,
    RestartLinuxTabs { conf_path: String },
    GuiControl(GuiControlRequest),
}

static PENDING_EVENTS: OnceLock<Mutex<VecDeque<LinuxVmEvent>>> = OnceLock::new();
static SPAWN_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static VM_OP_GEN: AtomicU64 = AtomicU64::new(0);
static REPORTED_BOOT_MOUNT_SEQ: AtomicU64 = AtomicU64::new(0);
static FALLBACK_SLOT: AtomicU32 = AtomicU32::new(0);
static GUI_CONTROL_STOP: AtomicBool = AtomicBool::new(false);
static VM_READY: AtomicBool = AtomicBool::new(false);
static DOCKER_SETUP_IN_PROGRESS: AtomicBool = AtomicBool::new(false);
static READINESS_WATCHER_RUNNING: AtomicBool = AtomicBool::new(false);

/// Non-blocking check used by the GUI thread to know whether the Linux VM is
/// currently in `VmPhase::Ready`.
pub fn is_vm_ready() -> bool {
    VM_READY.load(Ordering::Acquire)
}

pub fn set_vm_ready(ready: bool) {
    VM_READY.store(ready, Ordering::Release);
}

/// Non-blocking check used by the terminal renderer to show an indeterminate
/// progress bar on Linux Machine tabs while Docker is installing/setting up.
pub fn is_docker_setup_in_progress() -> bool {
    DOCKER_SETUP_IN_PROGRESS.load(Ordering::Acquire)
}

fn set_docker_setup_in_progress(active: bool, proxy: Option<&EventLoopProxy>) {
    let prev = DOCKER_SETUP_IN_PROGRESS.swap(active, Ordering::AcqRel);
    if prev != active
        && let Some(proxy) = proxy
    {
        proxy.wake_up();
    }
}

struct DockerProgressGuard<'a> {
    proxy: &'a EventLoopProxy,
}

impl Drop for DockerProgressGuard<'_> {
    fn drop(&mut self) {
        set_docker_setup_in_progress(false, Some(self.proxy));
    }
}

/// Returns `true` when the Linux VM is in `VmPhase::Error` or unreachable
/// (so closing a failed Linux Machine tab skips the busy-close confirmation).
pub fn is_vm_in_error_or_unreachable(storage_dir: &Path) -> bool {
    if VM_READY.load(Ordering::Acquire) {
        return false;
    }
    let paths = active_paths(storage_dir.to_path_buf());
    match query_status_with_timeout(&paths, Duration::from_millis(50)) {
        Ok(status) => status.state == VmPhase::Error,
        Err(_) => true,
    }
}

fn pending_events() -> &'static Mutex<VecDeque<LinuxVmEvent>> {
    PENDING_EVENTS.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn spawn_lock() -> &'static Mutex<()> {
    SPAWN_LOCK.get_or_init(|| Mutex::new(()))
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

pub fn bump_generation() -> u64 {
    VM_OP_GEN.fetch_add(1, Ordering::AcqRel) + 1
}

/// Resolves active `VmPaths`, applying any active fallback slot (in-memory or
/// persisted in `runtime_dir/active-slot` so GUI, `linux-attach`, and `navix cp`
/// share the same slot across processes).
pub fn active_paths(storage_dir: PathBuf) -> VmPaths {
    let base = VmPaths::new(storage_dir);
    let mut slot = FALLBACK_SLOT.load(Ordering::Acquire);
    if slot == 0
        && let Ok(raw) = fs::read_to_string(&base.active_slot_path)
        && let Ok(persisted) = raw.trim().parse::<u32>()
        && persisted != 0
    {
        slot = persisted;
        FALLBACK_SLOT.store(slot, Ordering::Release);
    }
    if slot == 0 {
        base
    } else {
        base.with_fallback_slot(slot)
    }
}

fn set_active_fallback_slot(base: &VmPaths, slot: u32) {
    FALLBACK_SLOT.store(slot, Ordering::Release);
    let _ = ensure_private_dir(&base.runtime_dir);
    if slot == 0 {
        let _ = fs::remove_file(&base.active_slot_path);
    } else {
        let _ = fs::write(&base.active_slot_path, slot.to_string());
    }
}

/// Returns the active fallback slot number if one was allocated.
pub fn active_slot() -> Option<u32> {
    let slot = FALLBACK_SLOT.load(Ordering::Acquire);
    if slot != 0 {
        return Some(slot);
    }
    let base = VmPaths::new(LinuxMachine::default_storage_path());
    fs::read_to_string(&base.active_slot_path)
        .ok()
        .and_then(|raw| raw.trim().parse::<u32>().ok())
        .filter(|&s| s != 0)
}

/// Starts the main-terminal GUI control Unix socket server so Settings TUI
/// buttons delegate all VM stop/kill/restart/recreate work to the main terminal.
pub fn start_gui_control_server(proxy: EventLoopProxy) {
    GUI_CONTROL_STOP.store(false, Ordering::Release);
    let paths = VmPaths::new(LinuxMachine::default_storage_path());
    if let Err(err) = ensure_private_dir(&paths.runtime_dir) {
        error!(error = %format!("{err:#}"), "failed to prepare private runtime dir for GUI control socket");
        return;
    }
    let _ = fs::remove_file(&paths.gui_control_socket_path);
    let listener = match UnixListener::bind(&paths.gui_control_socket_path) {
        Ok(l) => l,
        Err(err) => {
            error!(
                error = %err,
                path = %paths.gui_control_socket_path.display(),
                "failed to bind GUI control socket"
            );
            return;
        },
    };
    restrict_socket_permissions(&paths.gui_control_socket_path);
    let _ = listener.set_nonblocking(true);
    let sock_path = paths.gui_control_socket_path;

    let _ = thread::Builder::new()
        .name("linux-vm-gui-ctl".to_owned())
        .spawn(move || {
            while !GUI_CONTROL_STOP.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        if let Ok(req) = read_json::<_, GuiControlRequest>(&mut stream) {
                            let msg = match &req {
                                GuiControlRequest::RestartVm => {
                                    "Restarting running Linux VM in background…".to_owned()
                                },
                                GuiControlRequest::RecreateVm => {
                                    "Recreating clean Linux VM in background…".to_owned()
                                },
                                GuiControlRequest::DeleteDownloadedImages { .. } => {
                                    "Stopping VM and deleting downloaded images…".to_owned()
                                },
                                GuiControlRequest::ReloadConfig => {
                                    "Config reload queued.".to_owned()
                                },
                            };
                            push_event(LinuxVmEvent::GuiControl(req), &proxy);
                            let _ = write_json(
                                &mut stream,
                                &GuiControlResponse {
                                    ok: true,
                                    message: msg,
                                },
                            );
                        }
                    },
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(40));
                    },
                    Err(_) => {
                        thread::sleep(Duration::from_millis(80));
                    },
                }
            }
            let _ = fs::remove_file(&sock_path);
        });
}

pub fn stop_gui_control_server() {
    GUI_CONTROL_STOP.store(true, Ordering::Release);
    set_vm_ready(false);
    set_docker_setup_in_progress(false, None);
    let paths = VmPaths::new(LinuxMachine::default_storage_path());
    let _ = fs::remove_file(&paths.gui_control_socket_path);
}

/// Sends a VM action from Settings TUI to the running main Navix terminal GUI.
/// Returns `Ok(Some(msg))` when handled by the main terminal, or `Ok(None)` if
/// no main terminal GUI is listening.
pub fn send_gui_control_request(req: &GuiControlRequest) -> Result<Option<GuiControlResponse>> {
    let paths = VmPaths::new(LinuxMachine::default_storage_path());
    let mut stream = match UnixStream::connect(&paths.gui_control_socket_path) {
        Ok(s) => s,
        Err(_) => return Ok(None),
    };
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    write_json(&mut stream, req)?;
    let resp: GuiControlResponse = read_json(&mut stream)?;
    Ok(Some(resp))
}

pub fn is_daemon_reachable(paths: &VmPaths) -> bool {
    query_status(paths).is_ok()
}

pub fn query_status(paths: &VmPaths) -> Result<VmStatus> {
    query_status_with_timeout(paths, Duration::from_secs(2))
}

fn query_status_with_timeout(paths: &VmPaths, timeout: Duration) -> Result<VmStatus> {
    let mut stream = UnixStream::connect(&paths.socket_path)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    write_json(&mut stream, &DaemonRequest::Status)?;
    let resp: DaemonResponse = read_json(&mut stream)?;
    let status = resp
        .status
        .ok_or_else(|| anyhow::anyhow!("daemon returned empty status"))?;
    set_vm_ready(status.state == VmPhase::Ready);
    Ok(status)
}

fn adopt_parent(paths: &VmPaths, pid: u32) -> Result<()> {
    let mut stream = UnixStream::connect(&paths.socket_path)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    write_json(&mut stream, &DaemonRequest::AdoptParent { pid })?;
    let resp: DaemonResponse = read_json(&mut stream)?;
    if !resp.ok {
        bail!(
            "{}",
            resp.error
                .unwrap_or_else(|| "daemon rejected parent adoption".to_owned())
        );
    }
    Ok(())
}

pub fn adopt_parent_if_running(paths: &VmPaths, pid: u32) -> Result<()> {
    adopt_parent(paths, pid)
}

fn acquire_spawn_file_lock(paths: &VmPaths) -> Result<File> {
    ensure_private_dir(&paths.runtime_dir)?;
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&paths.spawn_lock_path)
        .with_context(|| {
            format!(
                "failed to open spawn lock {}",
                paths.spawn_lock_path.display()
            )
        })?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
    if rc != 0 {
        bail!(
            "failed to acquire cross-process spawn lock: {}",
            std::io::Error::last_os_error()
        );
    }
    Ok(file)
}

/// Ensures the single per-app Linux VM daemon is running and listening.
/// Serialized across processes via `spawn.lock` (`flock`) + daemon `flock` so
/// opening multiple tabs or restoring sessions never triggers duplicate VMs.
pub fn ensure_daemon_running(conf_path: &str, lm: &LinuxMachine) -> Result<VmPaths> {
    ensure_daemon_running_for_parent(conf_path, lm, Some(std::process::id()))
}

pub fn ensure_daemon_running_for_parent(
    conf_path: &str,
    lm: &LinuxMachine,
    parent_pid: Option<u32>,
) -> Result<VmPaths> {
    let _in_proc_guard = spawn_lock().lock().unwrap_or_else(|e| e.into_inner());
    let base = VmPaths::new(lm.resolved_storage_path());
    let _cross_proc_lock = acquire_spawn_file_lock(&base)?;

    let mut paths = active_paths(lm.resolved_storage_path());
    if is_daemon_reachable(&paths) {
        if let Some(pid) = parent_pid
            && adopt_parent(&paths, pid).is_ok()
        {
            return Ok(paths);
        }
        if parent_pid.is_none() {
            return Ok(paths);
        }
    }

    if !try_cleanup_leaked_vm(&paths) {
        let slot = parent_pid.unwrap_or_else(std::process::id);
        set_active_fallback_slot(&base, slot);
        paths = base.with_fallback_slot(slot);
    }

    let owner_pid = parent_pid.unwrap_or_else(std::process::id);
    let exe = env::current_exe().context("failed to resolve navix executable path")?;
    let mut cmd = Command::new(exe);
    cmd.args([
        "linux-vm-daemon",
        "--config",
        conf_path,
        "--parent-pid",
        &owner_pid.to_string(),
    ]);
    if let Some(slot) = active_slot() {
        cmd.args(["--slot", &slot.to_string()]);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Detach into a dedicated session and process group so closing the
    // `linux-attach` PTY that spawned the daemon never delivers SIGHUP/SIGTERM
    // to `linux-vm-daemon` (e.g. when Docker always-on or other Linux tabs
    // should keep the VM alive).
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }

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
pub fn shutdown_vm(paths: &VmPaths, cleanup_instance: bool, allow_download_finish: bool) {
    set_vm_ready(false);
    set_docker_setup_in_progress(false, None);
    if let Ok(mut stream) = UnixStream::connect(&paths.socket_path) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let _ = write_json(
            &mut stream,
            &DaemonRequest::Shutdown {
                cleanup_instance,
                allow_download_finish,
            },
        );
        let _: Result<DaemonResponse> = read_json(&mut stream);
    }

    if allow_download_finish {
        // If a download is actively running, let the daemon finish saving the
        // image and exit on its own instead of force-killing it.
        if let Ok(status) = query_status(paths)
            && status.state.is_downloading()
        {
            return;
        }
    }

    let pid = read_daemon_pid(paths);
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        let alive = pid.is_some_and(pid_is_alive);
        if !alive && !paths.socket_path.exists() {
            if cleanup_instance {
                let _ = paths.cleanup_instance();
            }
            return;
        }
        thread::sleep(Duration::from_millis(80));
    }

    let stopped = try_cleanup_leaked_vm(paths);
    if cleanup_instance {
        if stopped {
            let _ = paths.cleanup_instance();
        } else {
            error!("leaked Linux VM daemon is still alive; skipped instance cleanup");
        }
    }
    if !stopped {
        error!("leaked Linux VM daemon is still alive after forced shutdown timeout");
    }
}

/// Fast non-blocking shutdown request used when closing the main terminal window
/// while `docker` always-on mode is disabled.
pub fn request_shutdown_on_window_close(paths: &VmPaths, cleanup_instance: bool) {
    set_vm_ready(false);
    set_docker_setup_in_progress(false, None);
    if let Ok(mut stream) = UnixStream::connect(&paths.socket_path) {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
        let _ = write_json(
            &mut stream,
            &DaemonRequest::Shutdown {
                cleanup_instance,
                allow_download_finish: false,
            },
        );
        let _: Result<DaemonResponse> = read_json(&mut stream);
    } else if !is_vm_daemon_pid_alive(paths) {
        let _ = fs::remove_file(&paths.docker_socket_path);
    }
}

/// Attempts to terminate a leaked/unresponsive VM daemon and clean stale files.
/// Returns `true` if no leaked process remains alive, `false` if killing failed.
pub fn try_cleanup_leaked_vm(paths: &VmPaths) -> bool {
    let mut killed = true;
    if let Some(pid) = read_daemon_pid(paths)
        && pid != std::process::id()
        && pid_is_alive(pid)
    {
        if !pid_looks_like_vm_daemon(pid) {
            warn!(
                pid,
                "stale Linux VM PID file points to an unrelated process; leaving it untouched"
            );
        } else {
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
                thread::sleep(Duration::from_millis(150));
                if pid_is_alive(pid) {
                    killed = false;
                }
            }
        }
    }
    if killed {
        let _ = fs::remove_file(&paths.socket_path);
        let _ = fs::remove_file(&paths.pid_path);
        let _ = fs::remove_file(&paths.docker_socket_path);
    }
    killed
}

fn is_vm_daemon_pid_alive(paths: &VmPaths) -> bool {
    read_daemon_pid(paths).is_some_and(|pid| {
        pid != std::process::id() && pid_is_alive(pid) && pid_looks_like_vm_daemon(pid)
    })
}

fn pid_looks_like_vm_daemon(pid: u32) -> bool {
    let Ok(output) = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
    else {
        return false;
    };
    String::from_utf8_lossy(&output.stdout).contains("linux-vm-daemon")
}

/// Startup coordinator (runs on a background thread, never blocks UI):
/// - Reuses a healthy leaked VM if present (adopting the new GUI PID).
/// - Kills an unreachable leaked VM (or allocates a fresh slot if kill fails) and always notifies
///   the user via an error toast.
/// - Starts the VM if Linux tabs were restored or `docker` always-on is enabled.
pub fn spawn_startup_lifecycle(
    conf_path: String,
    lm: LinuxMachine,
    has_linux_tabs: bool,
    proxy: EventLoopProxy,
) {
    let gen_id = bump_generation();
    ensure_readiness_watcher(lm.resolved_storage_path(), proxy.clone());
    let _ = thread::Builder::new()
        .name("linux-vm-startup".to_owned())
        .spawn(move || {
            let base = VmPaths::new(lm.resolved_storage_path());
            let mut allocated_fallback = false;
            {
                let _cross_lock = acquire_spawn_file_lock(&base).ok();
                let paths = active_paths(lm.resolved_storage_path());
                let had_leak_marker = paths.socket_path.exists() || is_vm_daemon_pid_alive(&paths);

                if is_daemon_reachable(&paths) && adopt_parent(&paths, std::process::id()).is_ok() {
                    drop(_cross_lock);
                    if !lm.docker {
                        // A previous always-on session may have left the daemon in
                        // keep-alive mode; clear it so it follows this GUI's lifetime
                        // and can never leak after the window closes.
                        let _ = send_setup_docker(&paths, false);
                    }
                    if !has_linux_tabs && !lm.docker {
                        shutdown_vm(&paths, !lm.persist_vm, true);
                        return;
                    }
                    if lm.docker {
                        monitor_boot_and_docker(&paths, gen_id, has_linux_tabs, &lm, &proxy);
                    } else if has_linux_tabs {
                        watch_boot_mount_errors(&paths, gen_id, &proxy);
                    }
                    return;
                }

                if had_leak_marker {
                    if try_cleanup_leaked_vm(&paths) {
                        warn!("found an unresponsive leaked Linux VM; stopped it and cleaned up");
                        push_event(
                            LinuxVmEvent::Toast(
                                "Found an unresponsive leaked Linux VM; stopped it and cleaned up."
                                    .to_owned(),
                            ),
                            &proxy,
                        );
                    } else {
                        let slot = std::process::id();
                        set_active_fallback_slot(&base, slot);
                        allocated_fallback = true;
                        error!(
                            slot,
                            "could not stop leaked Linux VM; falling back to fresh VM socket slot"
                        );
                        push_event(
                            LinuxVmEvent::Toast(
                                "Could not stop a leaked Linux VM; using a fresh VM instance."
                                    .to_owned(),
                            ),
                            &proxy,
                        );
                    }
                }
            }

            if has_linux_tabs || lm.docker {
                match ensure_daemon_running(&conf_path, &lm) {
                    Ok(active) => {
                        let _ = adopt_parent(&active, std::process::id());
                        if allocated_fallback && has_linux_tabs {
                            push_event(
                                LinuxVmEvent::RestartLinuxTabs {
                                    conf_path: conf_path.clone(),
                                },
                                &proxy,
                            );
                        }
                        if lm.docker {
                            monitor_boot_and_docker(&active, gen_id, has_linux_tabs, &lm, &proxy);
                        } else {
                            watch_boot_mount_errors(&active, gen_id, &proxy);
                        }
                    },
                    Err(err) => {
                        error!(error = %format!("{err:#}"), "failed to start Linux VM at startup");
                        if lm.docker {
                            push_event(LinuxVmEvent::DockerFailed(format!("{err:#}")), &proxy);
                        } else {
                            push_event(
                                LinuxVmEvent::Toast(format!("Linux VM failed to start: {err:#}")),
                                &proxy,
                            );
                        }
                    },
                }
            }
        });
}

/// Spawns a background shutdown when the last Linux tab closes (preserving any
/// active download so it finishes in the background).
pub fn spawn_shutdown_vm(paths: VmPaths, cleanup_instance: bool, allow_download_finish: bool) {
    bump_generation();
    set_vm_ready(false);
    set_docker_setup_in_progress(false, None);
    let _ = thread::Builder::new()
        .name("linux-vm-shutdown".to_owned())
        .spawn(move || shutdown_vm(&paths, cleanup_instance, allow_download_finish));
}

/// Spawns a background thread to restart the VM if and only if it is currently running,
/// then automatically reconnects all active Linux tabs & panes.
pub fn spawn_restart_running_vm(
    conf_path: String,
    lm: LinuxMachine,
    has_linux_tabs: bool,
    proxy: EventLoopProxy,
) {
    let gen_id = bump_generation();
    set_vm_ready(false);
    ensure_readiness_watcher(lm.resolved_storage_path(), proxy.clone());
    let _ = thread::Builder::new()
        .name("linux-vm-restart".to_owned())
        .spawn(move || {
            let paths = active_paths(lm.resolved_storage_path());
            if !is_daemon_reachable(&paths) {
                push_event(
                    LinuxVmEvent::Toast("Linux VM is not running.".to_owned()),
                    &proxy,
                );
                return;
            }
            shutdown_vm(&paths, false, false);
            if VM_OP_GEN.load(Ordering::Acquire) != gen_id {
                return;
            }
            match ensure_daemon_running(&conf_path, &lm) {
                Ok(active) => {
                    if has_linux_tabs {
                        push_event(
                            LinuxVmEvent::RestartLinuxTabs {
                                conf_path: conf_path.clone(),
                            },
                            &proxy,
                        );
                    }
                    if lm.docker {
                        monitor_boot_and_docker(&active, gen_id, has_linux_tabs, &lm, &proxy);
                    } else {
                        watch_boot_mount_errors(&active, gen_id, &proxy);
                    }
                },
                Err(err) => {
                    error!(error = %format!("{err:#}"), "failed to restart Linux VM");
                    if lm.docker {
                        push_event(LinuxVmEvent::DockerFailed(format!("{err:#}")), &proxy);
                    } else {
                        push_event(
                            LinuxVmEvent::Toast(format!("Failed to restart Linux VM: {err:#}")),
                            &proxy,
                        );
                    }
                },
            }
        });
}

/// Stops the VM if running, wipes all VM instance state/files (`instance/`),
/// starts a fresh clean VM from the verified base image, and reconnects active
/// Linux tabs & panes.
pub fn spawn_recreate_vm(
    conf_path: String,
    lm: LinuxMachine,
    has_linux_tabs: bool,
    proxy: EventLoopProxy,
) {
    let gen_id = bump_generation();
    set_vm_ready(false);
    ensure_readiness_watcher(lm.resolved_storage_path(), proxy.clone());
    let _ = thread::Builder::new()
        .name("linux-vm-recreate".to_owned())
        .spawn(move || {
            let paths = active_paths(lm.resolved_storage_path());
            let was_running = is_daemon_reachable(&paths);
            if was_running {
                shutdown_vm(&paths, true, false);
            }
            if is_daemon_reachable(&paths) || is_vm_daemon_pid_alive(&paths) {
                let _ = try_cleanup_leaked_vm(&paths);
            }
            if is_daemon_reachable(&paths) || is_vm_daemon_pid_alive(&paths) {
                push_event(
                    LinuxVmEvent::Toast(
                        "Could not stop the running Linux VM; instance state was not deleted."
                            .to_owned(),
                    ),
                    &proxy,
                );
                return;
            }
            if let Err(err) = paths.cleanup_instance() {
                error!(error = %format!("{err:#}"), "failed to clean Linux VM instance state");
                push_event(
                    LinuxVmEvent::Toast(format!("Failed to clean VM state: {err:#}")),
                    &proxy,
                );
                return;
            }
            if VM_OP_GEN.load(Ordering::Acquire) != gen_id {
                return;
            }
            if !(was_running || has_linux_tabs || lm.docker) {
                push_event(
                    LinuxVmEvent::Toast(
                        "VM state cleared; next launch will start fresh.".to_owned(),
                    ),
                    &proxy,
                );
                return;
            }
            match ensure_daemon_running(&conf_path, &lm) {
                Ok(active) => {
                    if has_linux_tabs {
                        push_event(
                            LinuxVmEvent::RestartLinuxTabs {
                                conf_path: conf_path.clone(),
                            },
                            &proxy,
                        );
                    }
                    if lm.docker {
                        monitor_boot_and_docker(&active, gen_id, has_linux_tabs, &lm, &proxy);
                    } else {
                        watch_boot_mount_errors(&active, gen_id, &proxy);
                    }
                },
                Err(err) => {
                    error!(error = %format!("{err:#}"), "failed to recreate Linux VM");
                    if lm.docker {
                        push_event(LinuxVmEvent::DockerFailed(format!("{err:#}")), &proxy);
                    } else {
                        push_event(
                            LinuxVmEvent::Toast(format!("Failed to recreate Linux VM: {err:#}")),
                            &proxy,
                        );
                    }
                },
            }
        });
}

/// Stops/kills the VM, deletes all downloaded base images, checksums, partial
/// downloads, and VM instance state, and disables `linux_machine.docker`.
pub fn spawn_delete_all_images(storage_dir: PathBuf, proxy: EventLoopProxy) {
    let gen_id = bump_generation();
    set_vm_ready(false);
    set_docker_setup_in_progress(false, Some(&proxy));
    let _ = thread::Builder::new()
        .name("linux-vm-delete-images".to_owned())
        .spawn(move || {
            let paths = active_paths(storage_dir.clone());
            shutdown_vm(&paths, true, false);
            if VM_OP_GEN.load(Ordering::Acquire) != gen_id {
                return;
            }
            if is_daemon_reachable(&paths) || is_vm_daemon_pid_alive(&paths) {
                let _ = try_cleanup_leaked_vm(&paths);
            }
            if is_daemon_reachable(&paths) || is_vm_daemon_pid_alive(&paths) {
                push_event(LinuxVmEvent::DisableDockerConfig, &proxy);
                push_event(
                    LinuxVmEvent::Toast(
                        "Could not stop the running Linux VM; downloaded images were not deleted."
                            .to_owned(),
                    ),
                    &proxy,
                );
                return;
            }
            match delete_all_images_and_state(&storage_dir) {
                Ok(removed) => {
                    if VM_OP_GEN.load(Ordering::Acquire) != gen_id {
                        return;
                    }
                    push_event(LinuxVmEvent::DisableDockerConfig, &proxy);
                    let msg = if removed == 0 {
                        "Linux VM stopped and cleaned up (no downloaded images found).".to_owned()
                    } else {
                        format!(
                            "Stopped Linux VM, deleted {removed} image/state item(s), and disabled Docker."
                        )
                    };
                    push_event(LinuxVmEvent::Toast(msg), &proxy);
                },
                Err(err) => {
                    error!(error = %format!("{err:#}"), "failed to delete downloaded Linux images");
                    if VM_OP_GEN.load(Ordering::Acquire) == gen_id {
                        push_event(LinuxVmEvent::DisableDockerConfig, &proxy);
                        push_event(
                            LinuxVmEvent::Toast(format!("Failed to delete Linux images: {err:#}")),
                            &proxy,
                        );
                    }
                },
            }
        });
}

/// Handles toggling `linux_machine.docker` (merged always-on + Docker Engine)
/// completely off the UI thread.
pub fn spawn_toggle_docker(
    conf_path: String,
    lm: LinuxMachine,
    enable: bool,
    has_linux_tabs: bool,
    proxy: EventLoopProxy,
) {
    let gen_id = bump_generation();
    if enable {
        set_docker_setup_in_progress(true, Some(&proxy));
        ensure_readiness_watcher(lm.resolved_storage_path(), proxy.clone());
    } else {
        set_docker_setup_in_progress(false, Some(&proxy));
    }
    let _ = thread::Builder::new()
        .name("linux-vm-docker-toggle".to_owned())
        .spawn(move || {
            let paths = active_paths(lm.resolved_storage_path());
            if !enable {
                if is_daemon_reachable(&paths) {
                    let _ = send_setup_docker(&paths, false);
                }
                let _ = fs::remove_file(&paths.docker_socket_path);
                if !has_linux_tabs {
                    shutdown_vm(&paths, !lm.persist_vm, true);
                }
                return;
            }

            let active = match ensure_daemon_running(&conf_path, &lm) {
                Ok(p) => p,
                Err(err) => {
                    error!(error = %format!("{err:#}"), "failed to start Linux VM for Docker mode");
                    set_docker_setup_in_progress(false, Some(&proxy));
                    if VM_OP_GEN.load(Ordering::Acquire) == gen_id {
                        push_event(LinuxVmEvent::DockerFailed(format!("{err:#}")), &proxy);
                    }
                    return;
                },
            };
            monitor_boot_and_docker(&active, gen_id, has_linux_tabs, &lm, &proxy);
        });
}

fn send_setup_docker(paths: &VmPaths, enable: bool) -> Result<()> {
    let mut stream = UnixStream::connect(&paths.socket_path)?;
    // Guest `setup_docker` allows up to 600s apt-get update + 900s apt-get install + startup.
    stream.set_read_timeout(Some(Duration::from_secs(1600)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    write_json(&mut stream, &DaemonRequest::SetupDocker { enable })?;
    let resp: DaemonResponse = read_json(&mut stream)?;
    if !resp.ok {
        bail!(
            "{}",
            resp.error
                .unwrap_or_else(|| "Docker setup failed inside VM".to_owned())
        );
    }
    Ok(())
}

fn monitor_boot_and_docker(
    paths: &VmPaths,
    gen_id: u64,
    has_linux_tabs: bool,
    lm: &LinuxMachine,
    proxy: &EventLoopProxy,
) {
    let _progress_guard = DockerProgressGuard { proxy };
    loop {
        if VM_OP_GEN.load(Ordering::Acquire) != gen_id {
            return;
        }
        match query_status(paths) {
            Ok(status) => match status.state {
                VmPhase::Ready => {
                    report_boot_mount_errors(paths, &status, proxy);
                    if status.docker_ready {
                        return;
                    }
                    if let Some(err) = status.docker_error {
                        error!(error = %err, "Linux VM Docker setup reported error");
                        if !has_linux_tabs {
                            shutdown_vm(paths, !lm.persist_vm, false);
                        }
                        if VM_OP_GEN.load(Ordering::Acquire) == gen_id {
                            push_event(LinuxVmEvent::DockerFailed(err), proxy);
                        }
                        return;
                    }
                    set_docker_setup_in_progress(true, Some(proxy));
                    if let Err(err) = send_setup_docker(paths, true) {
                        error!(error = %format!("{err:#}"), "Linux VM Docker setup failed");
                        if !has_linux_tabs {
                            shutdown_vm(paths, !lm.persist_vm, false);
                        }
                        if VM_OP_GEN.load(Ordering::Acquire) == gen_id {
                            push_event(LinuxVmEvent::DockerFailed(format!("{err:#}")), proxy);
                        }
                    }
                    return;
                },
                VmPhase::Error => {
                    let detail = status.error.unwrap_or(status.message);
                    error!(error = %detail, "Linux VM entered error phase during Docker boot");
                    if !has_linux_tabs {
                        shutdown_vm(paths, !lm.persist_vm, false);
                    }
                    if VM_OP_GEN.load(Ordering::Acquire) == gen_id {
                        push_event(LinuxVmEvent::DockerFailed(detail), proxy);
                    }
                    return;
                },
                VmPhase::Stopping => return,
                VmPhase::Preparing
                | VmPhase::Downloading
                | VmPhase::Verifying
                | VmPhase::Converting
                | VmPhase::Booting => {
                    set_docker_setup_in_progress(true, Some(proxy));
                },
            },
            Err(err) => {
                error!(error = %format!("{err:#}"), "Linux VM daemon became unavailable during Docker boot");
                if !has_linux_tabs {
                    let _ = try_cleanup_leaked_vm(paths);
                }
                if VM_OP_GEN.load(Ordering::Acquire) == gen_id {
                    push_event(
                        LinuxVmEvent::DockerFailed(format!("VM daemon unavailable: {err:#}")),
                        proxy,
                    );
                }
                return;
            },
        }
        thread::sleep(Duration::from_millis(300));
    }
}

/// Ensures a single background status watcher is tracking live VM readiness
/// (`is_vm_ready()`) and reporting any initial boot mount errors without ever
/// blocking the GUI thread.
pub fn spawn_watch_boot_mounts(storage_dir: PathBuf, proxy: EventLoopProxy) {
    ensure_readiness_watcher(storage_dir, proxy);
}

fn ensure_readiness_watcher(storage_dir: PathBuf, proxy: EventLoopProxy) {
    if READINESS_WATCHER_RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = thread::Builder::new()
        .name("linux-vm-readiness".to_owned())
        .spawn(move || {
            while !GUI_CONTROL_STOP.load(Ordering::Acquire) {
                let paths = active_paths(storage_dir.clone());
                if paths.socket_path.exists() {
                    match query_status(&paths) {
                        Ok(status) => {
                            let ready = status.state == VmPhase::Ready;
                            set_vm_ready(ready);
                            if status.docker_installing {
                                set_docker_setup_in_progress(true, Some(&proxy));
                            } else if status.docker_ready {
                                set_docker_setup_in_progress(false, Some(&proxy));
                            }
                            if ready {
                                report_boot_mount_errors(&paths, &status, &proxy);
                            }
                        },
                        Err(_) => {
                            set_vm_ready(false);
                            set_docker_setup_in_progress(false, Some(&proxy));
                        },
                    }
                } else {
                    set_vm_ready(false);
                    set_docker_setup_in_progress(false, Some(&proxy));
                }
                thread::sleep(Duration::from_millis(350));
            }
            set_vm_ready(false);
            READINESS_WATCHER_RUNNING.store(false, Ordering::Release);
        });
}

fn watch_boot_mount_errors(paths: &VmPaths, gen_id: u64, proxy: &EventLoopProxy) {
    loop {
        if VM_OP_GEN.load(Ordering::Acquire) != gen_id {
            return;
        }
        match query_status(paths) {
            Ok(status) => match status.state {
                VmPhase::Ready => {
                    report_boot_mount_errors(paths, &status, proxy);
                    return;
                },
                VmPhase::Error | VmPhase::Stopping => return,
                VmPhase::Preparing
                | VmPhase::Downloading
                | VmPhase::Verifying
                | VmPhase::Converting
                | VmPhase::Booting => {},
            },
            Err(_) => return,
        }
        thread::sleep(Duration::from_millis(350));
    }
}

fn report_boot_mount_errors(paths: &VmPaths, status: &VmStatus, proxy: &EventLoopProxy) {
    if status.mount_errors.is_empty() || status.boot_seq == 0 {
        return;
    }
    let daemon_pid = read_daemon_pid(paths).unwrap_or(0) as u64;
    let token = (daemon_pid << 32) | (status.boot_seq & 0xffff_ffff);
    let prev = REPORTED_BOOT_MOUNT_SEQ.swap(token, Ordering::AcqRel);
    if prev == token {
        return;
    }
    for err in &status.mount_errors {
        error!(error = %err, "Linux VM initial mount error");
    }
    push_event(
        LinuxVmEvent::Toast(format_mount_error_toast(&status.mount_errors)),
        proxy,
    );
}

fn format_mount_error_toast(errs: &[String]) -> String {
    if errs.len() == 1 {
        errs[0].clone()
    } else {
        format!(
            "{} (+{} more — see log for details)",
            errs[0],
            errs.len() - 1
        )
    }
}

/// Pushes updated mounts live to the running VM on a background thread, logs
/// every failed mount, and reports a human-readable error toast without stopping
/// valid mounts.
pub fn spawn_sync_mounts(lm: LinuxMachine, proxy: EventLoopProxy) {
    let _ = thread::Builder::new()
        .name("linux-vm-mount-sync".to_owned())
        .spawn(move || match sync_mounts(&lm) {
            Ok(errs) if !errs.is_empty() => {
                for err in &errs {
                    error!(error = %err, "Linux VM folder mount error");
                }
                push_event(LinuxVmEvent::Toast(format_mount_error_toast(&errs)), &proxy);
            },
            Err(err) => {
                error!(error = %format!("{err:#}"), "Linux VM mount sync failed");
                push_event(
                    LinuxVmEvent::Toast(format!("Linux mount sync failed: {err:#}")),
                    &proxy,
                );
            },
            Ok(_) => {},
        });
}

pub fn sync_mounts(lm: &LinuxMachine) -> Result<Vec<String>> {
    let paths = active_paths(lm.resolved_storage_path());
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
