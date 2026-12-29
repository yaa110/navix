#[cfg(test)]
use std::cell::RefCell;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process,
    process::{Command, Stdio},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow};
use libc::{EPERM, SIGKILL, SIGTERM};
use tracing::{info, warn};

use crate::{
    manifest::{Config, Spec as _},
    quick_terminal::{
        autostart,
        events::QuickEventQueue,
        ipc::{self, IpcRequest, IpcResponse, PROTOCOL_VERSION},
        paths::{QuickPaths, quick_paths},
    },
};

#[derive(Clone, Debug)]
pub struct ControllerEnv {
    pub paths: QuickPaths,
    pub autostart_path: PathBuf,
    pub exe: PathBuf,
    pub conf_path: PathBuf,
}

fn production_env(conf_path: &str) -> Option<ControllerEnv> {
    let main_exe = env::current_exe().ok()?;
    let main_exe = fs::canonicalize(&main_exe).unwrap_or(main_exe);
    Some(ControllerEnv {
        paths: quick_paths()?,
        autostart_path: autostart::autostart_path()?,
        exe: resolve_helper_exe(&main_exe),
        conf_path: PathBuf::from(conf_path),
    })
}

/// Returns the bundled helper executable nested inside `Navix.app`.
///
/// The helper must run from its own `.app` bundle (with its own bundle ID)
/// rather than from `Contents/MacOS/navix`, otherwise LaunchServices treats
/// it as the same `run.navix` application and routes Dock reopen events to
/// the background helper after the main window closes.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn macos_helper_bundle_exe(main_exe: &Path) -> Option<PathBuf> {
    let contents = main_exe.parent()?.parent()?;
    Some(contents.join("Library/LoginItems/NavixQuick.app/Contents/MacOS/navix"))
}

pub(crate) fn resolve_helper_exe(main_exe: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    if let Some(helper) = macos_helper_bundle_exe(main_exe)
        && helper.is_file()
    {
        return helper;
    }
    main_exe.to_path_buf()
}

#[cfg(test)]
thread_local! {
    static TEST_ENV: RefCell<Option<ControllerEnv>> = const { RefCell::new(None) };
}

#[cfg(test)]
pub fn with_test_env<R>(env: ControllerEnv, f: impl FnOnce() -> R) -> R {
    struct Reset(Option<ControllerEnv>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_ENV.with(|slot| *slot.borrow_mut() = self.0.clone());
        }
    }
    let previous = TEST_ENV.with(|slot| slot.borrow_mut().replace(env));
    let _reset = Reset(previous);
    f()
}

fn resolve_env(conf_path: &str) -> Option<ControllerEnv> {
    #[cfg(test)]
    if let Some(mut env) = TEST_ENV.with(|slot| slot.borrow().clone()) {
        env.conf_path = PathBuf::from(conf_path);
        return Some(env);
    }
    production_env(conf_path)
}

pub fn sync_from_config(conf_path: &str) -> Result<()> {
    let conf = Config::new(conf_path)?;
    let Some(env) = resolve_env(conf_path) else {
        return Ok(());
    };
    sync_config_with(&env, conf.quick_terminal.enabled)
}

fn uses_platform_autostart(env: &ControllerEnv) -> bool {
    autostart::autostart_path().as_deref() == Some(env.autostart_path.as_path())
}

fn install_autostart(env: &ControllerEnv) -> Result<()> {
    if uses_platform_autostart(env) {
        autostart::install(&env.paths, &env.exe, &env.conf_path)?;
    } else {
        autostart::install_at(&env.autostart_path, &env.exe, &env.conf_path)?;
    }
    Ok(())
}

fn uninstall_autostart(env: &ControllerEnv) -> Result<()> {
    if uses_platform_autostart(env) {
        autostart::uninstall()?;
    } else {
        autostart::uninstall_at(&env.autostart_path)?;
    }
    Ok(())
}

/// Applies the enabled/disabled lifecycle policy using explicit paths.
fn has_runtime_artifacts(env: &ControllerEnv) -> bool {
    env.autostart_path.exists() || env.paths.root.exists()
}

pub fn sync_config_with(env: &ControllerEnv, enabled: bool) -> Result<()> {
    if enabled {
        install_autostart(env)?;
        ensure_running_with(env)?;
        // Notify an already-running helper about the new config without
        // blocking startup/reload for another full timeout.
        let _ = ipc::send_request(
            &env.paths.socket,
            &IpcRequest::ReloadConfig,
            Duration::from_millis(500),
        );
    } else if has_runtime_artifacts(env) {
        stop_and_clean_with(env)?;
    }
    Ok(())
}

pub fn ensure_running(conf_path: &str) -> Result<()> {
    let Some(env) = resolve_env(conf_path) else {
        return Ok(());
    };
    if !config_enabled(&env) {
        return Ok(());
    }
    ensure_running_with(&env)
}

const WATCHDOG_INTERVAL: Duration = Duration::from_secs(2);

/// Keeps the detached Quick Terminal helper alive while the main app runs.
pub struct QuickWatchdog {
    stop: Arc<(Mutex<bool>, Condvar)>,
}

impl Drop for QuickWatchdog {
    fn drop(&mut self) {
        let (lock, condvar) = &*self.stop;
        let mut stopped = lock.lock().unwrap_or_else(|err| err.into_inner());
        *stopped = true;
        condvar.notify_all();
    }
}

pub fn spawn_watchdog(conf_path: &str) -> QuickWatchdog {
    spawn_watchdog_inner(resolve_env(conf_path), WATCHDOG_INTERVAL)
}

#[cfg(test)]
pub(crate) fn spawn_watchdog_for_env(env: ControllerEnv, interval: Duration) -> QuickWatchdog {
    spawn_watchdog_inner(Some(env), interval)
}

fn spawn_watchdog_inner(env: Option<ControllerEnv>, interval: Duration) -> QuickWatchdog {
    let stop = Arc::new((Mutex::new(false), Condvar::new()));
    let Some(env) = env else {
        return QuickWatchdog { stop };
    };
    let thread_stop = Arc::clone(&stop);
    if let Err(err) = thread::Builder::new()
        .name("navix-quick-watchdog".to_owned())
        .spawn(move || watchdog_loop(env, thread_stop, interval))
    {
        warn!(error = %err, "failed to spawn quick terminal watchdog");
    }
    QuickWatchdog { stop }
}

fn watchdog_loop(env: ControllerEnv, stop: Arc<(Mutex<bool>, Condvar)>, interval: Duration) {
    let (lock, condvar) = &*stop;
    let mut last_error = None;
    loop {
        let stopped = {
            let guard = lock.lock().unwrap_or_else(|err| err.into_inner());
            if *guard {
                break;
            }
            let (guard, _) = condvar
                .wait_timeout(guard, interval)
                .unwrap_or_else(|err| err.into_inner());
            *guard
        };
        if stopped {
            break;
        }
        if !config_enabled(&env) {
            last_error = None;
            continue;
        }
        match ensure_running_with(&env) {
            Ok(()) => last_error = None,
            Err(err) => {
                let message = err.to_string();
                if last_error.as_deref() != Some(message.as_str()) {
                    warn!(
                        error = %err,
                        path = %env.conf_path.display(),
                        "quick terminal watchdog failed to ensure helper"
                    );
                    last_error = Some(message);
                }
            },
        }
    }
}

/// Returns true when the helper speaks the current protocol and, when its
/// on-disk executable is available, was started from the same binary.
pub(crate) fn helper_response_compatible(
    response: &IpcResponse,
    expected_build_id: Option<&str>,
) -> bool {
    if response.version != ipc::PROTOCOL_VERSION {
        return false;
    }
    match expected_build_id {
        Some(expected) => response.helper_build_id.as_deref() == Some(expected),
        None => true,
    }
}

fn terminate_stale_helper(env: &ControllerEnv, response: &IpcResponse) {
    let pid = ipc::read_lock_pid(&env.paths.lock).unwrap_or(response.pid);
    if pid == process::id() {
        warn!("refusing to terminate quick terminal helper matching current process");
        return;
    }
    if !pid_alive(pid) {
        return;
    }
    info!(pid, "terminating stale quick terminal helper");
    terminate_pid(pid);
}

pub fn ensure_running_with(env: &ControllerEnv) -> Result<()> {
    let expected_build_id = ipc::executable_build_id(&env.exe);
    match ipc::send_request(
        &env.paths.socket,
        &IpcRequest::EnsureRunning,
        Duration::from_millis(400),
    ) {
        Ok(response) if !response.ok => {
            return Err(anyhow!(
                "quick terminal helper refused ensure-running: {}",
                response.error.unwrap_or_else(|| "unknown error".to_owned())
            ));
        },
        Ok(response) if helper_response_compatible(&response, expected_build_id.as_deref()) => {
            return Ok(());
        },
        Ok(response) => {
            info!(
                pid = response.pid,
                version = response.version,
                "restarting incompatible quick terminal helper"
            );
            terminate_stale_helper(env, &response);
        },
        Err(_) => {},
    }

    let mut command = Command::new(&env.exe);
    command
        .arg("quick-terminal")
        .arg("--config")
        .arg(&env.conf_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    let mut child = command.spawn().map_err(|err| {
        anyhow!(
            "failed to spawn quick terminal helper {}: {err}",
            env.exe.display()
        )
    })?;
    // Reap the detached child if it exits while the main app is still alive,
    // so disabling does not wait on a zombie process.
    thread::spawn(move || {
        let _ = child.wait();
    });

    let deadline = Instant::now() + Duration::from_millis(900);
    while Instant::now() < deadline {
        match ipc::send_request(
            &env.paths.socket,
            &IpcRequest::EnsureRunning,
            Duration::from_millis(150),
        ) {
            Ok(response) if !response.ok => {
                return Err(anyhow!(
                    "quick terminal helper reported an error: {}",
                    response.error.unwrap_or_else(|| "unknown error".to_owned())
                ));
            },
            Ok(response) if helper_response_compatible(&response, expected_build_id.as_deref()) => {
                return Ok(());
            },
            Ok(response) => {
                return Err(anyhow!(
                    "quick terminal helper is running an incompatible build (protocol {}, build {})",
                    response.version,
                    response.helper_build_id.as_deref().unwrap_or("unknown")
                ));
            },
            Err(_) => thread::sleep(Duration::from_millis(25)),
        }
    }
    Err(anyhow!(
        "quick terminal helper did not become ready within 900ms"
    ))
}

fn config_enabled(env: &ControllerEnv) -> bool {
    Config::new(&env.conf_path).is_ok_and(|config| config.quick_terminal.enabled)
}

pub fn request_toggle(conf_path: &str) -> Result<()> {
    let Some(env) = resolve_env(conf_path) else {
        return Ok(());
    };
    if !config_enabled(&env) {
        return Ok(());
    }
    request_toggle_with(&env)
}

pub fn request_toggle_with(env: &ControllerEnv) -> Result<()> {
    request_with_retry(env, IpcRequest::Toggle)
}

pub fn request_show(conf_path: &str) -> Result<()> {
    request_for_config(conf_path, IpcRequest::Show)
}

pub fn request_hide(conf_path: &str) -> Result<()> {
    let Some(env) = resolve_env(conf_path) else {
        return Ok(());
    };
    request_with_retry(&env, IpcRequest::Hide)
}

fn request_for_config(conf_path: &str, request: IpcRequest) -> Result<()> {
    let Some(env) = resolve_env(conf_path) else {
        return Ok(());
    };
    if !config_enabled(&env) {
        return Ok(());
    }
    request_with_retry(&env, request)
}

pub fn request_reload(conf_path: &str) -> Result<()> {
    let Some(env) = resolve_env(conf_path) else {
        return Ok(());
    };
    request_with_retry(&env, IpcRequest::ReloadConfig)
}

fn request_with_retry(env: &ControllerEnv, request: IpcRequest) -> Result<()> {
    let expected_build_id = ipc::executable_build_id(&env.exe);
    match ipc::send_request(&env.paths.socket, &request, Duration::from_millis(400)) {
        Ok(response) if !response.ok => {
            return Err(anyhow!(
                "quick terminal helper rejected request: {}",
                response.error.unwrap_or_else(|| "unknown error".to_owned())
            ));
        },
        Ok(response) if helper_response_compatible(&response, expected_build_id.as_deref()) => {
            return Ok(());
        },
        Ok(response) => {
            info!(
                pid = response.pid,
                version = response.version,
                "replacing incompatible quick terminal helper"
            );
            terminate_stale_helper(env, &response);
            ensure_running_with(env)?;
        },
        Err(_) => {
            ensure_running_with(env)?;
        },
    }
    let response = ipc::send_request(&env.paths.socket, &request, Duration::from_millis(800))?;
    if !response.ok {
        Err(anyhow!(
            "quick terminal helper rejected request: {}",
            response.error.unwrap_or_else(|| "unknown error".to_owned())
        ))
    } else if !helper_response_compatible(&response, expected_build_id.as_deref()) {
        Err(anyhow!(
            "quick terminal helper is still running an incompatible build"
        ))
    } else {
        Ok(())
    }
}

pub fn stop_and_clean(conf_path: &str) -> Result<()> {
    let Some(env) = resolve_env(conf_path) else {
        return Ok(());
    };
    stop_and_clean_with(&env)
}

pub fn stop_and_clean_with(env: &ControllerEnv) -> Result<()> {
    let confirmed_pid = match ipc::send_request(
        &env.paths.socket,
        &IpcRequest::ShutdownAndClean,
        Duration::from_millis(400),
    ) {
        Ok(response) if response.ok => Some(response.pid),
        _ => None,
    };
    // Remove the login entry before waiting for the helper to exit, so a
    // settings child killed by PTY SIGHUP can never leave a stale autostart.
    uninstall_autostart(env)?;
    let pid = confirmed_pid.or_else(|| ipc::read_lock_pid(&env.paths.lock));
    if let Some(pid) = pid
        && pid != process::id()
        && !wait_for_pid_exit(pid, Duration::from_secs(2))
    {
        // Even if the helper missed the IPC shutdown (crash/unresponsive old
        // build), do not leave an orphaned background process behind.
        terminate_pid(pid);
    }
    env.paths.remove_all()?;
    Ok(())
}

fn wait_for_pid_exit(pid: u32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !pid_alive(pid) {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    !pid_alive(pid)
}

fn pid_alive(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    let result = unsafe { libc::kill(pid, 0) };
    result == 0 || io::Error::last_os_error().raw_os_error() == Some(EPERM)
}

fn terminate_pid(pid: u32) {
    let Ok(pid) = i32::try_from(pid) else {
        return;
    };
    if pid <= 0 {
        return;
    }
    unsafe {
        libc::kill(pid, SIGTERM);
    }
    if !wait_for_pid_exit(pid as u32, Duration::from_millis(500)) {
        unsafe {
            libc::kill(pid, SIGKILL);
        }
        let _ = wait_for_pid_exit(pid as u32, Duration::from_millis(200));
    }
}

/// Processes one IPC request against the shared queue and returns its reply.
pub fn handle_ipc_request(
    request: IpcRequest,
    events: &QuickEventQueue,
    cleanup: &AtomicBool,
) -> IpcResponse {
    use crate::quick_terminal::events::QuickEvent;
    let visible = events.is_visible();
    let helper_build_id = events.helper_build_id();
    let mut response = match request {
        IpcRequest::Ping => IpcResponse::ok(visible),
        IpcRequest::EnsureRunning => match events.hotkey_error() {
            Some(error) => IpcResponse {
                ok: false,
                version: PROTOCOL_VERSION,
                pid: process::id(),
                visible,
                error: Some(error),
                helper_build_id: None,
            },
            None => IpcResponse::ok(visible),
        },
        IpcRequest::ReloadConfig => {
            events.push(QuickEvent::ReloadConfig);
            IpcResponse::ok(visible)
        },
        IpcRequest::Show => {
            events.push(QuickEvent::Show);
            IpcResponse::ok(visible)
        },
        IpcRequest::Hide => {
            events.push(QuickEvent::Hide);
            IpcResponse::ok(visible)
        },
        IpcRequest::Toggle => {
            events.push(QuickEvent::Toggle);
            IpcResponse::ok(visible)
        },
        IpcRequest::ShutdownAndClean => {
            cleanup.store(true, Ordering::Release);
            events.request_cleanup();
            events.push(QuickEvent::ShutdownAndClean);
            IpcResponse::ok(visible)
        },
    };
    response.helper_build_id = helper_build_id;
    response
}
