use std::{
    env, fs,
    os::unix::net::UnixStream,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};

use crate::{
    linux_vm::{
        paths::VmPaths,
        protocol::{
            DaemonRequest, DaemonResponse, MountEntrySpec, VmStatus, read_json, write_json,
        },
    },
    manifest::{LinuxMachine, expand_tilde},
};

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
