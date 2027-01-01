use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    linux_vm::{
        cloud_init, download,
        paths::{DownloadedImage, ImageRegistry, VmPaths, host_arch_slug},
        protocol::{
            DaemonRequest, DaemonResponse, DownloadProgress, GUEST_VSOCK_PORT, MountEntrySpec,
            VmPhase, VmStatus, read_frame, read_json, write_frame, write_json,
        },
        qcow2, volumes,
        vz::{VsockStream, VzHandle, VzVmSpec},
    },
    manifest::{Config, LinuxDistro, LinuxMachine, Spec, expand_tilde},
};

struct DaemonState {
    status: VmStatus,
    vm: Option<Arc<VzHandle>>,
    configured_mounts: Vec<MountEntrySpec>,
    volume_mounts: Vec<MountEntrySpec>,
    shutting_down: bool,
}

impl DaemonState {
    fn new(distro: LinuxDistro) -> Self {
        Self {
            status: VmStatus {
                state: VmPhase::Preparing,
                message: format!("Preparing {}…", distro.display_name()),
                progress: None,
                error: None,
                distro: distro.display_name().to_owned(),
                version: None,
            },
            vm: None,
            configured_mounts: Vec::new(),
            volume_mounts: Vec::new(),
            shutting_down: false,
        }
    }
}

/// Runs the single per-app Linux VM supervisor daemon.
pub fn run_daemon(conf_path: &str, parent_pid: Option<u32>) -> Result<()> {
    let conf = Config::new(conf_path).unwrap_or_else(|_| {
        let mut c = Config::default();
        c.mutate();
        c
    });
    let paths = VmPaths::new(conf.linux_machine.resolved_storage_path());
    fs::create_dir_all(&paths.runtime_dir)?;
    fs::create_dir_all(&paths.storage_dir)?;

    let _lock = acquire_exclusive_lock(&paths.lock_path)?;
    let _ = fs::remove_file(&paths.socket_path);
    fs::write(&paths.pid_path, std::process::id().to_string())?;

    let listener = UnixListener::bind(&paths.socket_path).with_context(|| {
        format!(
            "failed to bind VM control socket {}",
            paths.socket_path.display()
        )
    })?;
    listener.set_nonblocking(true)?;

    let state = Arc::new(Mutex::new(DaemonState::new(conf.linux_machine.linux)));
    let stop_flag = Arc::new(AtomicBool::new(false));
    let boot_in_progress = Arc::new(AtomicBool::new(false));

    if let Some(ppid) = parent_pid {
        spawn_parent_watcher(ppid, Arc::clone(&state), Arc::clone(&stop_flag));
    }

    spawn_boot_worker(
        conf_path.to_owned(),
        paths.clone(),
        Arc::clone(&state),
        Arc::clone(&boot_in_progress),
        Arc::clone(&stop_flag),
    );

    spawn_volume_watcher(Arc::clone(&state), Arc::clone(&stop_flag));

    while !stop_flag.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let state_c = Arc::clone(&state);
                let stop_c = Arc::clone(&stop_flag);
                let boot_c = Arc::clone(&boot_in_progress);
                let conf_c = conf_path.to_owned();
                let paths_c = paths.clone();
                thread::spawn(move || {
                    handle_client(stream, &conf_c, &paths_c, state_c, boot_c, stop_c);
                });
            },
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
            },
            Err(_) => {
                thread::sleep(Duration::from_millis(50));
            },
        }
    }

    let vm = state.lock().unwrap_or_else(|e| e.into_inner()).vm.take();
    if let Some(vm) = vm {
        vm.shutdown();
    }
    let _ = fs::remove_file(&paths.socket_path);
    let _ = fs::remove_file(&paths.pid_path);
    Ok(())
}

fn acquire_exclusive_lock(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)
        .with_context(|| format!("failed to open lock file {}", path.display()))?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        bail!("another Linux VM daemon is already running");
    }
    Ok(file)
}

fn spawn_parent_watcher(ppid: u32, state: Arc<Mutex<DaemonState>>, stop_flag: Arc<AtomicBool>) {
    thread::Builder::new()
        .name("linux-vm-parent-watch".to_owned())
        .spawn(move || {
            let kq = unsafe { libc::kqueue() };
            if kq < 0 {
                return;
            }
            let ev = libc::kevent {
                ident: ppid as usize,
                filter: libc::EVFILT_PROC,
                flags: libc::EV_ADD | libc::EV_ONESHOT,
                fflags: libc::NOTE_EXIT,
                data: 0,
                udata: std::ptr::null_mut(),
            };
            let mut out: libc::kevent = unsafe { std::mem::zeroed() };
            let rc = unsafe { libc::kevent(kq, &ev, 1, &mut out, 1, std::ptr::null()) };
            unsafe { libc::close(kq) };
            // Either kevent observed parent exit or failed (ESRCH: parent already gone).
            if rc >= 0 || unsafe { *libc::__error() } == libc::ESRCH {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.shutting_down = true;
                guard.status.state = VmPhase::Stopping;
                guard.status.message = "Shutting down Linux VM…".to_owned();
                drop(guard);
                stop_flag.store(true, Ordering::Release);
            }
        })
        .ok();
}

fn spawn_volume_watcher(state: Arc<Mutex<DaemonState>>, stop_flag: Arc<AtomicBool>) {
    thread::Builder::new()
        .name("linux-vm-volume-watch".to_owned())
        .spawn(move || {
            let mut last = Vec::<MountEntrySpec>::new();
            while !stop_flag.load(Ordering::Acquire) {
                thread::sleep(Duration::from_secs(2));
                if stop_flag.load(Ordering::Acquire) {
                    break;
                }
                let ready_vm = {
                    let guard = state.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.status.state != VmPhase::Ready {
                        None
                    } else {
                        guard.vm.clone()
                    }
                };
                let Some(vm) = ready_vm else {
                    continue;
                };
                let current = volumes::discover_removable_volumes();
                if current != last {
                    last = current.clone();
                    let configured = {
                        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                        guard.volume_mounts = current;
                        guard.configured_mounts.clone()
                    };
                    let _ = apply_all_mounts(&vm, &configured, &last);
                }
            }
        })
        .ok();
}

fn spawn_boot_worker(
    conf_path: String,
    paths: VmPaths,
    state: Arc<Mutex<DaemonState>>,
    boot_in_progress: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
) {
    if boot_in_progress.swap(true, Ordering::AcqRel) {
        return;
    }
    thread::Builder::new()
        .name("linux-vm-boot".to_owned())
        .spawn(move || {
            let result = prepare_and_boot(&conf_path, &paths, &state, &stop_flag);
            if let Err(err) = result {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.status.state = VmPhase::Error;
                guard.status.progress = None;
                guard.status.message = "Linux VM failed to start".to_owned();
                guard.status.error = Some(format!("{err:#}"));
            }
            boot_in_progress.store(false, Ordering::Release);
        })
        .ok();
}

fn set_status(
    state: &Arc<Mutex<DaemonState>>,
    phase: VmPhase,
    message: impl Into<String>,
    progress: Option<DownloadProgress>,
    version: Option<String>,
) {
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    guard.status.state = phase;
    guard.status.message = message.into();
    guard.status.progress = progress;
    guard.status.error = None;
    if let Some(v) = version {
        guard.status.version = Some(v);
    }
}

fn prepare_and_boot(
    conf_path: &str,
    _paths: &VmPaths,
    state: &Arc<Mutex<DaemonState>>,
    stop_flag: &Arc<AtomicBool>,
) -> Result<()> {
    let conf = Config::new(conf_path).unwrap_or_else(|_| {
        let mut c = Config::default();
        c.mutate();
        c
    });
    let lm = &conf.linux_machine;
    let paths = VmPaths::new(lm.resolved_storage_path());
    fs::create_dir_all(&paths.storage_dir)?;
    fs::create_dir_all(&paths.runtime_dir)?;

    {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        guard.status.distro = lm.linux.display_name().to_owned();
        guard.status.version = None;
        guard.status.error = None;
    }

    let arch = host_arch_slug();
    let (root_disk, instance_key, version_label) = match lm.linux {
        LinuxDistro::Ubuntu | LinuxDistro::Alpine => {
            ensure_managed_distro_disk(lm, &paths, arch, state)?
        },
        LinuxDistro::Custom => resolve_custom_disk(lm, &paths, state)?,
    };

    if stop_flag.load(Ordering::Acquire) {
        return Ok(());
    }

    set_status(
        state,
        VmPhase::Booting,
        "Preparing cloud-init configuration…",
        None,
        version_label.clone(),
    );
    let cidata_disk = paths.cidata_path(&instance_key);
    let hostname = match lm.linux {
        LinuxDistro::Ubuntu => "navix-ubuntu",
        LinuxDistro::Alpine => "navix-alpine",
        LinuxDistro::Custom => "navix-linux",
    };
    cloud_init::write_cidata_image(&cidata_disk, &format!("navix-{instance_key}"), hostname)?;

    let configured_mounts: Vec<MountEntrySpec> = lm
        .mounts
        .iter()
        .filter(|m| !m.host.trim().is_empty() && !m.guest.trim().is_empty())
        .map(|m| MountEntrySpec {
            host: expand_tilde(m.host.trim()).to_string_lossy().into_owned(),
            guest: m.guest.trim().to_owned(),
            read_only: m.mode.is_read_only(),
        })
        .collect();
    let volume_mounts = volumes::discover_removable_volumes();
    let (initial_shares, _) = build_share_plan(&configured_mounts, &volume_mounts);

    set_status(
        state,
        VmPhase::Booting,
        format!("Starting {} virtual machine…", lm.linux.display_name()),
        None,
        version_label.clone(),
    );

    let spec = VzVmSpec {
        root_disk,
        cidata_disk,
        efi_vars: paths.distro_efi_vars_path(&instance_key),
        machine_id: paths.distro_machine_id_path(&instance_key),
        boot_log: paths.boot_log_path.clone(),
        cpus: lm.cpus,
        memory_gb: lm.memory_gb,
        initial_shares,
    };
    let vm = Arc::new(VzHandle::start(&spec)?);

    {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        guard.vm = Some(Arc::clone(&vm));
        guard.configured_mounts = configured_mounts.clone();
        guard.volume_mounts = volume_mounts.clone();
    }

    set_status(
        state,
        VmPhase::Booting,
        "Waiting for Linux guest agent (first boot may take ~20–40s)…",
        None,
        version_label.clone(),
    );
    wait_for_guest_agent(&vm, &paths.boot_log_path, stop_flag)?;

    let _ = apply_all_mounts(&vm, &configured_mounts, &volume_mounts);

    set_status(
        state,
        VmPhase::Ready,
        "Linux VM is ready",
        None,
        version_label,
    );
    Ok(())
}

fn ensure_managed_distro_disk(
    lm: &LinuxMachine,
    paths: &VmPaths,
    arch: &str,
    state: &Arc<Mutex<DaemonState>>,
) -> Result<(PathBuf, String, Option<String>)> {
    let distro = lm.linux;
    let instance_key = format!("{}-{arch}", distro.as_str());
    let mut registry = ImageRegistry::load(&paths.storage_dir);
    let reg_key = ImageRegistry::key(distro, arch);

    if let Some(existing) = registry.images.get(&reg_key) {
        let disk = paths.storage_dir.join(&existing.disk_file);
        if disk.is_file() {
            return Ok((disk, instance_key, Some(existing.version.clone())));
        }
    }

    set_status(
        state,
        VmPhase::Preparing,
        format!(
            "Checking latest official {} ({arch}) release…",
            distro.display_name()
        ),
        None,
        None,
    );
    let desc = download::resolve_official_image(distro)?;
    let qcow_path =
        paths
            .storage_dir
            .join(format!("{}-{}-{arch}.qcow2", distro.as_str(), desc.version));
    let raw_path = paths.distro_disk_path(distro, arch);

    set_status(
        state,
        VmPhase::Downloading,
        format!(
            "Downloading {} {} ({arch})…",
            distro.display_name(),
            desc.version
        ),
        Some(DownloadProgress {
            downloaded_bytes: 0,
            total_bytes: None,
            bytes_per_sec: 0,
        }),
        Some(desc.version.clone()),
    );

    let label = format!(
        "Downloading {} {} ({arch})…",
        distro.display_name(),
        desc.version
    );
    download::download_and_verify(&desc, &qcow_path, |progress| {
        set_status(
            state,
            VmPhase::Downloading,
            label.clone(),
            Some(progress),
            Some(desc.version.clone()),
        );
    })?;

    set_status(
        state,
        VmPhase::Converting,
        format!("Preparing sparse disk image ({} GB)…", lm.disk_gb),
        None,
        Some(desc.version.clone()),
    );
    let min_bytes = u64::from(lm.disk_gb.max(4)) * 1024 * 1024 * 1024;
    let tmp_raw = raw_path.with_extension("raw.tmp");
    if qcow2::is_qcow2(&qcow_path)? {
        qcow2::convert_qcow2_to_sparse_raw(&qcow_path, &tmp_raw, min_bytes, |done, total| {
            set_status(
                state,
                VmPhase::Converting,
                format!("Preparing sparse disk image ({} GB)…", lm.disk_gb),
                Some(DownloadProgress {
                    downloaded_bytes: done,
                    total_bytes: Some(total),
                    bytes_per_sec: 0,
                }),
                Some(desc.version.clone()),
            );
        })?;
        let _ = fs::remove_file(&qcow_path);
    } else {
        fs::rename(&qcow_path, &tmp_raw)?;
        let f = OpenOptions::new().write(true).open(&tmp_raw)?;
        if f.metadata()?.len() < min_bytes {
            f.set_len(min_bytes)?;
        }
    }
    fs::rename(&tmp_raw, &raw_path)?;

    let disk_file = raw_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("disk.raw")
        .to_owned();
    registry.images.insert(
        reg_key,
        DownloadedImage {
            distro: distro.as_str().to_owned(),
            version: desc.version.clone(),
            arch: arch.to_owned(),
            disk_file,
            source_url: desc.url,
            checksum: desc.checksum_hex,
        },
    );
    registry.save(&paths.storage_dir)?;
    Ok((raw_path, instance_key, Some(desc.version)))
}

fn resolve_custom_disk(
    lm: &LinuxMachine,
    paths: &VmPaths,
    state: &Arc<Mutex<DaemonState>>,
) -> Result<(PathBuf, String, Option<String>)> {
    let raw_cfg = lm
        .custom_image_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            anyhow!(
                "Custom Linux is selected, but `linux_machine.custom_image_path` is empty. Set a valid image path in Settings → Linux Machine."
            )
        })?;
    let path = expand_tilde(raw_cfg);
    if !path.is_file() {
        bail!(
            "Custom Linux image not found at `{}`. Verify the path or switch distribution in Settings → Linux Machine.",
            path.display()
        );
    }

    let mut hasher = Sha256::new();
    hasher.update(path.to_string_lossy().as_bytes());
    let key_hash = format!("{:x}", hasher.finalize());
    let short_hash = &key_hash[..12];
    let instance_key = format!("custom-{short_hash}");

    if qcow2::is_qcow2(&path)? {
        let cached_raw = paths.custom_qcow2_cache_path(short_hash);
        if !cached_raw.is_file() {
            set_status(
                state,
                VmPhase::Converting,
                format!("Converting custom QCOW2 image `{}`…", path.display()),
                None,
                None,
            );
            let tmp = cached_raw.with_extension("raw.tmp");
            qcow2::convert_qcow2_to_sparse_raw(&path, &tmp, 0, |done, total| {
                set_status(
                    state,
                    VmPhase::Converting,
                    format!("Converting custom QCOW2 image `{}`…", path.display()),
                    Some(DownloadProgress {
                        downloaded_bytes: done,
                        total_bytes: Some(total),
                        bytes_per_sec: 0,
                    }),
                    None,
                );
            })?;
            fs::rename(&tmp, &cached_raw)?;
        }
        Ok((cached_raw, instance_key, None))
    } else {
        // Boot raw custom image directly in-place (no copy).
        Ok((path, instance_key, None))
    }
}

fn wait_for_guest_agent(
    vm: &VzHandle,
    boot_log_path: &Path,
    stop_flag: &Arc<AtomicBool>,
) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline {
        if stop_flag.load(Ordering::Acquire) {
            bail!("VM startup cancelled");
        }
        if !vm.is_running() {
            let tail = read_boot_log_tail(boot_log_path);
            bail!(
                "Linux VM exited unexpectedly during boot (verify image architecture matches host {}).{}",
                host_arch_slug(),
                tail
            );
        }
        if let Ok(mut vsock) = vm.connect_vsock(GUEST_VSOCK_PORT) {
            let ping = json!({"op": "ping"});
            if write_json(&mut vsock, &ping).is_ok()
                && let Ok(reply) = read_json::<_, Value>(&mut vsock)
                && reply.get("ok").and_then(Value::as_bool) == Some(true)
            {
                return Ok(());
            }
        }
        thread::sleep(Duration::from_millis(500));
    }
    let tail = read_boot_log_tail(boot_log_path);
    bail!(
        "timed out waiting for guest agent inside Linux VM. Ensure the image is UEFI-bootable ({}) with cloud-init and virtio-vsock support.{}",
        host_arch_slug(),
        tail
    );
}

fn read_boot_log_tail(path: &Path) -> String {
    let Ok(raw) = fs::read_to_string(path) else {
        return String::new();
    };
    let lines: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return String::new();
    }
    let start = lines.len().saturating_sub(8);
    format!("\n\nLast console output:\n{}", lines[start..].join("\n"))
}

fn build_share_plan(
    configured: &[MountEntrySpec],
    volumes: &[MountEntrySpec],
) -> (Vec<(String, PathBuf, bool)>, Vec<Value>) {
    let mut shares = Vec::new();
    let mut agent_entries = Vec::new();
    let mut seen_guests = BTreeMap::<String, ()>::new();

    for (idx, m) in configured.iter().chain(volumes.iter()).enumerate() {
        if seen_guests.contains_key(&m.guest) {
            continue;
        }
        let host_path = expand_tilde(&m.host);
        if !host_path.is_dir() {
            continue;
        }
        let key = format!("m{idx}");
        seen_guests.insert(m.guest.clone(), ());
        shares.push((key.clone(), host_path, m.read_only));
        agent_entries.push(json!({
            "key": key,
            "guest": m.guest,
            "read_only": m.read_only,
        }));
    }
    (shares, agent_entries)
}

fn apply_all_mounts(
    vm: &VzHandle,
    configured: &[MountEntrySpec],
    volumes: &[MountEntrySpec],
) -> Vec<String> {
    let mut errors = Vec::new();
    for m in configured {
        let host_path = expand_tilde(&m.host);
        if !host_path.is_dir() {
            errors.push(format!(
                "{} -> {}: host directory does not exist",
                m.host, m.guest
            ));
        }
    }
    let (shares, agent_entries) = build_share_plan(configured, volumes);
    if let Err(err) = vm.update_shares(&shares) {
        errors.push(format!("VirtioFS update failed: {err:#}"));
        return errors;
    }
    match vm.connect_vsock(GUEST_VSOCK_PORT) {
        Ok(mut vsock) => {
            let req = json!({
                "op": "sync_mounts",
                "mounts": agent_entries,
            });
            if let Err(err) = write_json(&mut vsock, &req) {
                errors.push(format!("failed to send mounts to guest: {err:#}"));
            } else if let Ok(reply) = read_json::<_, Value>(&mut vsock)
                && let Some(arr) = reply.get("errors").and_then(Value::as_array)
            {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        errors.push(s.to_owned());
                    }
                }
            }
        },
        Err(err) => {
            errors.push(format!("guest agent unavailable for mount sync: {err:#}"));
        },
    }
    errors
}

fn handle_client(
    mut stream: UnixStream,
    conf_path: &str,
    paths: &VmPaths,
    state: Arc<Mutex<DaemonState>>,
    boot_in_progress: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
) {
    let Ok(req) = read_json::<_, DaemonRequest>(&mut stream) else {
        return;
    };
    match req {
        DaemonRequest::Status => {
            let status = state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .status
                .clone();
            let mut resp = DaemonResponse::ok();
            resp.status = Some(status);
            let _ = write_json(&mut stream, &resp);
        },
        DaemonRequest::Retry => {
            let can_retry = {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                if guard.status.state == VmPhase::Error {
                    guard.vm = None;
                    guard.status.state = VmPhase::Preparing;
                    guard.status.message = "Retrying Linux VM startup…".to_owned();
                    guard.status.error = None;
                    guard.status.progress = None;
                    true
                } else {
                    false
                }
            };
            if can_retry {
                spawn_boot_worker(
                    conf_path.to_owned(),
                    paths.clone(),
                    Arc::clone(&state),
                    Arc::clone(&boot_in_progress),
                    Arc::clone(&stop_flag),
                );
            }
            let _ = write_json(&mut stream, &DaemonResponse::ok());
        },
        DaemonRequest::SyncMounts { mounts } => {
            let (vm, volumes) = {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.configured_mounts = mounts.clone();
                (guard.vm.clone(), guard.volume_mounts.clone())
            };
            let mut resp = DaemonResponse::ok();
            if let Some(vm) = vm {
                resp.mount_errors = apply_all_mounts(&vm, &mounts, &volumes);
            }
            let _ = write_json(&mut stream, &resp);
        },
        DaemonRequest::OpenPty {
            cols,
            rows,
            cwd,
            term,
            colorterm,
        } => {
            let vm = state.lock().unwrap_or_else(|e| e.into_inner()).vm.clone();
            let Some(vm) = vm else {
                let _ = write_json(&mut stream, &DaemonResponse::err("Linux VM is not running"));
                return;
            };
            let Ok(mut vsock) = vm.connect_vsock(GUEST_VSOCK_PORT) else {
                let _ = write_json(
                    &mut stream,
                    &DaemonResponse::err("failed to connect to guest agent PTY service"),
                );
                return;
            };
            let agent_req = json!({
                "op": "open_pty",
                "cols": cols,
                "rows": rows,
                "cwd": cwd,
                "term": term,
                "colorterm": colorterm,
            });
            if let Err(err) = write_json(&mut vsock, &agent_req) {
                let _ = write_json(&mut stream, &DaemonResponse::err(err.to_string()));
                return;
            }
            match read_json::<_, Value>(&mut vsock) {
                Ok(reply) if reply.get("ok").and_then(Value::as_bool) == Some(true) => {
                    if write_json(&mut stream, &DaemonResponse::ok()).is_err() {
                        return;
                    }
                    bridge_framed_streams(stream, vsock);
                },
                Ok(reply) => {
                    let msg = reply
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("guest rejected PTY open");
                    let _ = write_json(&mut stream, &DaemonResponse::err(msg));
                },
                Err(err) => {
                    let _ = write_json(&mut stream, &DaemonResponse::err(err.to_string()));
                },
            }
        },
        DaemonRequest::CopyToVm { guest_path } => {
            let vm = state.lock().unwrap_or_else(|e| e.into_inner()).vm.clone();
            let Some(vm) = vm else {
                let _ = write_json(&mut stream, &DaemonResponse::err("Linux VM is not running"));
                return;
            };
            let Ok(mut vsock) = vm.connect_vsock(GUEST_VSOCK_PORT) else {
                let _ = write_json(
                    &mut stream,
                    &DaemonResponse::err("failed to connect to guest agent"),
                );
                return;
            };
            let agent_req = json!({"op": "copy_to_vm", "guest_path": guest_path});
            if write_json(&mut vsock, &agent_req).is_err() {
                let _ = write_json(
                    &mut stream,
                    &DaemonResponse::err("failed to initiate copy_to_vm"),
                );
                return;
            }
            match read_json::<_, Value>(&mut vsock) {
                Ok(reply) if reply.get("ok").and_then(Value::as_bool) == Some(true) => {
                    if write_json(&mut stream, &DaemonResponse::ok()).is_err() {
                        return;
                    }
                },
                Ok(reply) => {
                    let msg = reply
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("copy_to_vm rejected");
                    let _ = write_json(&mut stream, &DaemonResponse::err(msg));
                    return;
                },
                Err(err) => {
                    let _ = write_json(&mut stream, &DaemonResponse::err(err.to_string()));
                    return;
                },
            }
            // Stream tar chunks client -> guest until empty sentinel frame.
            while let Ok(Some(chunk)) = read_frame(&mut stream) {
                let done = chunk.is_empty();
                if write_frame(&mut vsock, &chunk).is_err() {
                    break;
                }
                if done {
                    break;
                }
            }
            match read_json::<_, Value>(&mut vsock) {
                Ok(reply) if reply.get("ok").and_then(Value::as_bool) == Some(true) => {
                    let _ = write_json(&mut stream, &DaemonResponse::ok());
                },
                Ok(reply) => {
                    let msg = reply
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("copy failed in guest");
                    let _ = write_json(&mut stream, &DaemonResponse::err(msg));
                },
                Err(err) => {
                    let _ = write_json(&mut stream, &DaemonResponse::err(err.to_string()));
                },
            }
        },
        DaemonRequest::CopyFromVm { guest_path } => {
            let vm = state.lock().unwrap_or_else(|e| e.into_inner()).vm.clone();
            let Some(vm) = vm else {
                let _ = write_json(&mut stream, &DaemonResponse::err("Linux VM is not running"));
                return;
            };
            let Ok(mut vsock) = vm.connect_vsock(GUEST_VSOCK_PORT) else {
                let _ = write_json(
                    &mut stream,
                    &DaemonResponse::err("failed to connect to guest agent"),
                );
                return;
            };
            let agent_req = json!({"op": "copy_from_vm", "guest_path": guest_path});
            if write_json(&mut vsock, &agent_req).is_err() {
                let _ = write_json(
                    &mut stream,
                    &DaemonResponse::err("failed to initiate copy_from_vm"),
                );
                return;
            }
            match read_json::<_, Value>(&mut vsock) {
                Ok(reply) if reply.get("ok").and_then(Value::as_bool) == Some(true) => {
                    let mut resp = DaemonResponse::ok();
                    resp.is_dir = reply
                        .get("is_dir")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if write_json(&mut stream, &resp).is_err() {
                        return;
                    }
                },
                Ok(reply) => {
                    let msg = reply
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("path not found in VM");
                    let _ = write_json(&mut stream, &DaemonResponse::err(msg));
                    return;
                },
                Err(err) => {
                    let _ = write_json(&mut stream, &DaemonResponse::err(err.to_string()));
                    return;
                },
            }
            while let Ok(Some(chunk)) = read_frame(&mut vsock) {
                let done = chunk.is_empty();
                if write_frame(&mut stream, &chunk).is_err() {
                    break;
                }
                if done {
                    break;
                }
            }
        },
        DaemonRequest::Shutdown => {
            {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.shutting_down = true;
                guard.status.state = VmPhase::Stopping;
                guard.status.message = "Shutting down Linux VM…".to_owned();
            }
            let _ = write_json(&mut stream, &DaemonResponse::ok());
            stop_flag.store(true, Ordering::Release);
        },
    }
}

fn bridge_framed_streams(unix_stream: UnixStream, vsock: VsockStream) {
    let Ok(mut unix_reader) = unix_stream.try_clone() else {
        return;
    };
    let mut unix_writer = unix_stream;
    let vsock = Arc::new(vsock);
    let vsock_fd = vsock.raw_fd();

    let vsock_for_tx = Arc::clone(&vsock);
    let tx = thread::spawn(move || {
        let mut fd_writer = RawFdIo(vsock_fd);
        while let Ok(Some(frame)) = read_frame(&mut unix_reader) {
            if write_frame(&mut fd_writer, &frame).is_err() {
                break;
            }
        }
        vsock_for_tx.shutdown_both();
    });

    let mut fd_reader = RawFdIo(vsock_fd);
    while let Ok(Some(frame)) = read_frame(&mut fd_reader) {
        if write_frame(&mut unix_writer, &frame).is_err() {
            break;
        }
    }
    let _ = unix_writer.shutdown(std::net::Shutdown::Both);
    vsock.shutdown_both();
    let _ = tx.join();
}

struct RawFdIo(i32);

impl Read for RawFdIo {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let n = unsafe { libc::read(self.0, buf.as_mut_ptr().cast(), buf.len()) };
            if n >= 0 {
                return Ok(n as usize);
            }
            let err = std::io::Error::last_os_error();
            if err.kind() != std::io::ErrorKind::Interrupted {
                return Err(err);
            }
        }
    }
}

impl Write for RawFdIo {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        loop {
            let n = unsafe { libc::write(self.0, buf.as_ptr().cast(), buf.len()) };
            if n >= 0 {
                return Ok(n as usize);
            }
            let err = std::io::Error::last_os_error();
            if err.kind() != std::io::ErrorKind::Interrupted {
                return Err(err);
            }
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
