use std::{
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use crate::{
    manifest::{Config, Spec as _},
    quick_terminal::{
        autostart,
        ipc::{self, IpcRequest, IpcResponse},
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
    Some(ControllerEnv {
        paths: quick_paths()?,
        autostart_path: autostart::autostart_path()?,
        exe: std::env::current_exe().ok()?,
        conf_path: PathBuf::from(conf_path),
    })
}

#[cfg(test)]
thread_local! {
    static TEST_ENV: std::cell::RefCell<Option<ControllerEnv>> = const { std::cell::RefCell::new(None) };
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

pub fn sync_from_config(conf_path: &str) -> anyhow::Result<()> {
    let conf = Config::new(conf_path)?;
    let Some(env) = resolve_env(conf_path) else {
        return Ok(());
    };
    sync_config_with(&env, conf.quick_terminal.enabled)
}

/// Applies the enabled/disabled lifecycle policy using explicit paths.
pub fn sync_config_with(env: &ControllerEnv, enabled: bool) -> anyhow::Result<()> {
    if enabled {
        autostart::install_at(&env.autostart_path, &env.exe, &env.conf_path)?;
        ensure_running_with(env)?;
    } else {
        stop_and_clean_with(env)?;
    }
    Ok(())
}

pub fn ensure_running(conf_path: &str) -> anyhow::Result<()> {
    let Some(env) = resolve_env(conf_path) else {
        return Ok(());
    };
    ensure_running_with(&env)
}

pub fn ensure_running_with(env: &ControllerEnv) -> anyhow::Result<()> {
    match ipc::send_request(
        &env.paths.socket,
        &IpcRequest::EnsureRunning,
        Duration::from_millis(500),
    ) {
        Ok(response) if response.ok => return Ok(()),
        Ok(response) => {
            return Err(anyhow::anyhow!(
                "quick terminal helper refused ensure-running: {}",
                response.error.unwrap_or_else(|| "unknown error".to_owned())
            ));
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
    let _child = command.spawn().map_err(|err| {
        anyhow::anyhow!(
            "failed to spawn quick terminal helper {}: {err}",
            env.exe.display()
        )
    })?;

    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if let Ok(response) = ipc::send_request(
            &env.paths.socket,
            &IpcRequest::Ping,
            Duration::from_millis(200),
        ) && response.ok
        {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

pub fn request_toggle(conf_path: &str) -> anyhow::Result<()> {
    let Some(env) = resolve_env(conf_path) else {
        return Ok(());
    };
    request_toggle_with(&env)
}

pub fn request_toggle_with(env: &ControllerEnv) -> anyhow::Result<()> {
    request_with_retry(env, IpcRequest::Toggle)
}

pub fn request_reload(conf_path: &str) -> anyhow::Result<()> {
    let Some(env) = resolve_env(conf_path) else {
        return Ok(());
    };
    request_with_retry(&env, IpcRequest::ReloadConfig)
}

fn request_with_retry(env: &ControllerEnv, request: IpcRequest) -> anyhow::Result<()> {
    match ipc::send_request(&env.paths.socket, &request, Duration::from_millis(500)) {
        Ok(response) if response.ok => return Ok(()),
        Ok(response) => {
            return Err(anyhow::anyhow!(
                "quick terminal helper rejected request: {}",
                response.error.unwrap_or_else(|| "unknown error".to_owned())
            ));
        },
        Err(_) => {
            ensure_running_with(env)?;
        },
    }
    let response = ipc::send_request(&env.paths.socket, &request, Duration::from_millis(1000))?;
    if response.ok {
        Ok(())
    } else {
        Err(anyhow::anyhow!(
            "quick terminal helper rejected request: {}",
            response.error.unwrap_or_else(|| "unknown error".to_owned())
        ))
    }
}

pub fn stop_and_clean(conf_path: &str) -> anyhow::Result<()> {
    let Some(env) = resolve_env(conf_path) else {
        return Ok(());
    };
    stop_and_clean_with(&env)
}

pub fn stop_and_clean_with(env: &ControllerEnv) -> anyhow::Result<()> {
    let pid = match ipc::send_request(
        &env.paths.socket,
        &IpcRequest::ShutdownAndClean,
        Duration::from_millis(500),
    ) {
        Ok(response) if response.ok => Some(response.pid),
        _ => ipc::read_lock_pid(&env.paths.lock),
    };
    if let Some(pid) = pid {
        wait_for_pid_exit(pid, Duration::from_secs(2));
    }
    let _ = autostart::uninstall_at(&env.autostart_path);
    env.paths.remove_all()?;
    Ok(())
}

fn wait_for_pid_exit(pid: u32, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline && pid_alive(pid) {
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn pid_alive(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    let result = unsafe { libc::kill(pid, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Processes one IPC request against the shared queue and returns its reply.
pub fn handle_ipc_request(
    request: IpcRequest,
    events: &crate::quick_terminal::events::QuickEventQueue,
    cleanup: &std::sync::atomic::AtomicBool,
) -> IpcResponse {
    use crate::quick_terminal::events::QuickEvent;
    let visible = events.is_visible();
    match request {
        IpcRequest::Ping => IpcResponse::ok(visible),
        IpcRequest::EnsureRunning => match events.hotkey_error() {
            Some(error) => IpcResponse {
                ok: false,
                version: crate::quick_terminal::ipc::PROTOCOL_VERSION,
                pid: std::process::id(),
                visible,
                error: Some(error),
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
            cleanup.store(true, std::sync::atomic::Ordering::Release);
            events.push(QuickEvent::ShutdownAndClean);
            IpcResponse::ok(visible)
        },
    }
}
