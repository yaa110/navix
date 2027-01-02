use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tracing::{error, warn};

use crate::{
    linux_vm::{
        cloud_init, download,
        paths::{
            DownloadedImage, ImageRegistry, VmPaths, clone_base_to_instance,
            compute_file_sha256_cancellable, ensure_private_dir, hex_lower, host_arch_slug,
            restrict_socket_permissions, verify_or_purge_base_image,
        },
        protocol::{
            DaemonRequest, DaemonResponse, DownloadProgress, GUEST_VSOCK_PORT, MountEntrySpec,
            VmPhase, VmStatus, read_frame, read_json, write_frame, write_json,
        },
        qcow2, volumes,
        vz::{VsockStream, VzHandle, VzVmSpec},
    },
    manifest::{Config, LinuxMachine, MIN_VM_DISK_GB, Spec, expand_tilde},
};

static MOUNT_RECONCILE_LOCK: Mutex<()> = Mutex::new(());
static SIGNAL_STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_term_signal(_: libc::c_int) {
    SIGNAL_STOP.store(true, Ordering::Release);
}

struct DockerBridgeHandle {
    stop: Arc<AtomicBool>,
    socket_path: PathBuf,
}

impl DockerBridgeHandle {
    fn stop_and_remove(&self) {
        self.stop.store(true, Ordering::Release);
        let _ = fs::remove_file(&self.socket_path);
    }
}

struct DaemonState {
    status: VmStatus,
    vm: Option<Arc<VzHandle>>,
    configured_mounts: Vec<MountEntrySpec>,
    volume_mounts: Vec<MountEntrySpec>,
    /// Simple per-mount state keyed by deterministic content-addressed share key.
    /// Any mount whose `(host, guest, read_only)` changes gets a new key so the
    /// old mount is deleted (unmounted) and the new one is created cleanly.
    applied_mounts: BTreeMap<String, MountEntrySpec>,
    /// Share keys currently published in the VM's VirtioFS directory share.
    /// Updating the share replaces all guest FUSE dentries, so only update it
    /// when this set actually changes.
    published_shares: BTreeSet<String>,
    docker_bridge: Option<DockerBridgeHandle>,
    persist_vm: bool,
    cleanup_instance_on_exit: bool,
    exit_after_download: bool,
    /// True while Docker always-on mode is active: the daemon keeps running
    /// (VM + Docker bridge) after the owning Navix GUI exits so the next launch
    /// can adopt it. Tracked in-daemon so an unreadable/racing config file can
    /// never tear down a healthy always-on VM.
    keep_alive_without_gui: bool,
    shutting_down: bool,
}

impl DaemonState {
    fn new(persist_vm: bool) -> Self {
        Self {
            status: VmStatus {
                state: VmPhase::Preparing,
                message: "Preparing Ubuntu Server…".to_owned(),
                progress: None,
                error: None,
                distro: "Ubuntu Server".to_owned(),
                version: None,
                docker_ready: false,
                docker_installing: false,
                docker_error: None,
                boot_seq: 0,
                mount_errors: Vec::new(),
            },
            vm: None,
            configured_mounts: Vec::new(),
            volume_mounts: Vec::new(),
            applied_mounts: BTreeMap::new(),
            published_shares: BTreeSet::new(),
            docker_bridge: None,
            persist_vm,
            cleanup_instance_on_exit: !persist_vm,
            exit_after_download: false,
            keep_alive_without_gui: false,
            shutting_down: false,
        }
    }
}

/// Runs the single per-app Linux VM supervisor daemon.
pub fn run_daemon(conf_path: &str, parent_pid: Option<u32>, slot: Option<u32>) -> Result<()> {
    let _log_guard = crate::log::Log::init(crate::log::LogOutput::File(Box::new(
        crate::log::Log::path(),
    )))
    .ok();
    let conf = load_config(conf_path)?;
    let mut paths = VmPaths::new(conf.linux_machine.resolved_storage_path());
    if let Some(tag) = slot {
        paths = paths.with_fallback_slot(tag);
    }
    ensure_private_dir(&paths.runtime_dir)?;
    fs::create_dir_all(&paths.storage_dir)?;

    SIGNAL_STOP.store(false, Ordering::Release);
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
        libc::signal(libc::SIGTERM, handle_term_signal as *const () as usize);
        libc::signal(libc::SIGINT, handle_term_signal as *const () as usize);
    }

    let _lock = acquire_exclusive_lock(&paths.lock_path)?;
    let _ = fs::remove_file(&paths.socket_path);
    let listener = UnixListener::bind(&paths.socket_path).with_context(|| {
        format!(
            "failed to bind VM control socket {}",
            paths.socket_path.display()
        )
    })?;
    restrict_socket_permissions(&paths.socket_path);
    listener.set_nonblocking(true)?;
    // Write PID only after the control socket is bound and accepting so
    // concurrent launchers never misclassify a starting daemon as leaked.
    fs::write(&paths.pid_path, std::process::id().to_string())?;

    let state = Arc::new(Mutex::new(DaemonState::new(conf.linux_machine.persist_vm)));
    let stop_flag = Arc::new(AtomicBool::new(false));
    let boot_in_progress = Arc::new(AtomicBool::new(false));
    let boot_handle: Arc<Mutex<Option<thread::JoinHandle<()>>>> = Arc::new(Mutex::new(None));
    let watched_ppid = Arc::new(AtomicU32::new(parent_pid.unwrap_or(0)));

    spawn_parent_watcher(
        conf_path.to_owned(),
        Arc::clone(&watched_ppid),
        Arc::clone(&state),
        Arc::clone(&stop_flag),
    );

    spawn_boot_worker(
        conf_path.to_owned(),
        paths.clone(),
        Arc::clone(&state),
        Arc::clone(&boot_in_progress),
        Arc::clone(&stop_flag),
        Arc::clone(&boot_handle),
    );

    spawn_volume_watcher(Arc::clone(&state), Arc::clone(&stop_flag));

    while !stop_flag.load(Ordering::Acquire) && !SIGNAL_STOP.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let state_c = Arc::clone(&state);
                let stop_c = Arc::clone(&stop_flag);
                let boot_c = Arc::clone(&boot_in_progress);
                let boot_h_c = Arc::clone(&boot_handle);
                let ppid_c = Arc::clone(&watched_ppid);
                let conf_c = conf_path.to_owned();
                let paths_c = paths.clone();
                thread::spawn(move || {
                    handle_client(
                        stream, &conf_c, &paths_c, state_c, boot_c, boot_h_c, ppid_c, stop_c,
                    );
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

    stop_flag.store(true, Ordering::Release);

    // Tear down any running VM and Docker bridge BEFORE joining `boot_thread`
    // so an in-flight vsock call (e.g. Docker apt-get setup or mount sync)
    // unblocks immediately instead of hanging shutdown.
    let (vm, bridge) = {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        (guard.vm.take(), guard.docker_bridge.take())
    };
    if let Some(bridge) = bridge {
        bridge.stop_and_remove();
    }
    if let Some(vm) = vm {
        vm.shutdown();
    }

    let boot_thread = boot_handle.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(handle) = boot_thread {
        let _ = handle.join();
    }

    let (late_vm, late_bridge, cleanup_instance) = {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        (
            guard.vm.take(),
            guard.docker_bridge.take(),
            guard.cleanup_instance_on_exit || !guard.persist_vm,
        )
    };
    if let Some(bridge) = late_bridge {
        bridge.stop_and_remove();
    }
    if let Some(vm) = late_vm {
        vm.shutdown();
    }
    if cleanup_instance {
        let _ = paths.cleanup_instance();
    }
    let _ = fs::remove_file(&paths.socket_path);
    let _ = fs::remove_file(&paths.pid_path);
    Ok(())
}

fn load_config(conf_path: &str) -> Result<Config> {
    if !Path::new(conf_path).exists() {
        let mut c = Config::default();
        c.mutate();
        return Ok(c);
    }
    Config::new(conf_path)
        .map_err(|err| anyhow::anyhow!("failed to load config {conf_path}: {err:#}"))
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

fn spawn_parent_watcher(
    conf_path: String,
    watched_ppid: Arc<AtomicU32>,
    state: Arc<Mutex<DaemonState>>,
    stop_flag: Arc<AtomicBool>,
) {
    thread::Builder::new()
        .name("linux-vm-parent-watch".to_owned())
        .spawn(move || {
            while !stop_flag.load(Ordering::Acquire) {
                let ppid = watched_ppid.load(Ordering::Acquire);
                if ppid == 0 {
                    thread::sleep(Duration::from_millis(500));
                    continue;
                }
                let alive = unsafe { libc::kill(ppid as libc::pid_t, 0) } == 0
                    || unsafe { *libc::__error() } == libc::EPERM;
                if !alive {
                    // Give a restarted GUI a brief window to adopt this daemon
                    // before tearing down the VM.
                    for _ in 0..20 {
                        if watched_ppid.load(Ordering::Acquire) != ppid
                            || stop_flag.load(Ordering::Acquire)
                        {
                            break;
                        }
                        thread::sleep(Duration::from_millis(100));
                    }
                    if watched_ppid.load(Ordering::Acquire) == ppid
                        && !stop_flag.load(Ordering::Acquire)
                    {
                        let latest_conf = load_config(&conf_path).ok();
                        let keep_alive = state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .keep_alive_without_gui;
                        if keep_alive {
                            // Keep the VM and Docker bridge running after the
                            // Navix window closes so the next Navix launch
                            // adopts and reuses it immediately.
                            watched_ppid.store(0, Ordering::Release);
                            continue;
                        }
                        let latest_persist = latest_conf.map(|conf| conf.linux_machine.persist_vm);
                        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(latest_persist) = latest_persist {
                            guard.persist_vm = latest_persist;
                            guard.cleanup_instance_on_exit = !latest_persist;
                        }
                        guard.shutting_down = true;
                        guard.status.state = VmPhase::Stopping;
                        guard.status.message = "Shutting down Linux VM…".to_owned();
                        drop(guard);
                        stop_flag.store(true, Ordering::Release);
                        break;
                    }
                }
                thread::sleep(Duration::from_millis(500));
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
                    {
                        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                        guard.volume_mounts = current.clone();
                    }
                    let (errs, completed) = reconcile_mounts(&vm, &state);
                    if completed {
                        last = current;
                    }
                    for err in errs {
                        error!(error = %err, "Linux VM removable volume mount error");
                    }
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
    boot_handle: Arc<Mutex<Option<thread::JoinHandle<()>>>>,
) {
    if boot_in_progress.swap(true, Ordering::AcqRel) {
        return;
    }
    let state_c = Arc::clone(&state);
    let stop_c = Arc::clone(&stop_flag);
    let boot_c = Arc::clone(&boot_in_progress);
    let spawn_result = thread::Builder::new()
        .name("linux-vm-boot".to_owned())
        .spawn(move || {
            let result = prepare_and_boot(&conf_path, &paths, &state_c, &stop_c);
            let error = result.err();
            if let Some(ref err) = error {
                // Tear down any partially started VM before reporting Error so
                // Retry cannot overlap two VMs using the same instance files.
                let vm = { state_c.lock().unwrap_or_else(|e| e.into_inner()).vm.take() };
                if let Some(vm) = vm {
                    vm.shutdown();
                }
                if !stop_c.load(Ordering::Acquire) {
                    error!(
                        error = %format!("{err:#}"),
                        "Ubuntu Server VM failed to start"
                    );
                }
            }
            // Clear the in-flight flag before publishing Error. A Retry that
            // observes Error can then reliably spawn a new boot worker.
            boot_c.store(false, Ordering::Release);
            if let Some(err) = error
                && !stop_c.load(Ordering::Acquire)
            {
                let mut guard = state_c.lock().unwrap_or_else(|e| e.into_inner());
                guard.vm = None;
                guard.status.state = VmPhase::Error;
                guard.status.progress = None;
                guard.status.message = "Ubuntu Server VM failed to start".to_owned();
                guard.status.error = Some(format!("{err:#}"));
            }
        });
    match spawn_result {
        Ok(handle) => {
            *boot_handle.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
        },
        Err(err) => {
            error!(error = %err, "failed to spawn Linux VM boot worker");
            boot_in_progress.store(false, Ordering::Release);
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard.status.state = VmPhase::Error;
            guard.status.progress = None;
            guard.status.message = "Ubuntu Server VM failed to start".to_owned();
            guard.status.error = Some(format!("failed to spawn boot worker: {err}"));
        },
    }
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
    paths: &VmPaths,
    state: &Arc<Mutex<DaemonState>>,
    stop_flag: &Arc<AtomicBool>,
) -> Result<()> {
    let conf = load_config(conf_path)?;
    let lm = &conf.linux_machine;
    fs::create_dir_all(&paths.storage_dir)?;
    fs::create_dir_all(&paths.runtime_dir)?;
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

    {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        guard.persist_vm = lm.persist_vm;
        guard.cleanup_instance_on_exit = !lm.persist_vm;
        guard.keep_alive_without_gui = lm.docker;
        guard.configured_mounts = configured_mounts.clone();
        guard.volume_mounts = volume_mounts.clone();
        guard.status.distro = "Ubuntu Server".to_owned();
        guard.status.error = None;
        guard.status.docker_ready = false;
        guard.status.docker_error = None;
        guard.status.mount_errors.clear();
        guard.applied_mounts.clear();
        guard.published_shares.clear();
    }

    let arch = host_arch_slug();
    let (base_image, version_label) =
        ensure_verified_ubuntu_base(lm, paths, arch, state, stop_flag)?;

    // If all Linux tabs closed while downloading (and docker isn't enabled),
    // finish saving the verified base image and exit cleanly without booting.
    if state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .exit_after_download
    {
        stop_flag.store(true, Ordering::Release);
        return Ok(());
    }

    if stop_flag.load(Ordering::Acquire) {
        return Ok(());
    }

    if !lm.persist_vm {
        paths
            .cleanup_instance()
            .context("failed to clear previous ephemeral VM state")?;
    }

    let instance_disk = paths.instance_disk_path();
    if !instance_disk.is_file() {
        set_status(
            state,
            VmPhase::Booting,
            "Creating fresh Ubuntu VM disk…",
            None,
            Some(version_label.clone()),
        );
        clone_base_to_instance(&base_image, &instance_disk)?;
    }

    // Grow the sparse instance disk to match `disk_gb` (shrinking an existing
    // persistent disk is never done automatically to avoid data loss).
    let target_disk_bytes = u64::from(lm.clamped_disk_gb()) * 1024 * 1024 * 1024;
    if let Ok(file) = OpenOptions::new().write(true).open(&instance_disk)
        && let Ok(meta) = file.metadata()
    {
        if meta.len() < target_disk_bytes {
            file.set_len(target_disk_bytes).with_context(|| {
                format!(
                    "failed to expand VM disk {} to {} GB",
                    instance_disk.display(),
                    lm.clamped_disk_gb()
                )
            })?;
        } else if meta.len() > target_disk_bytes {
            warn!(
                current_gb = meta.len() / (1024 * 1024 * 1024),
                configured_gb = lm.clamped_disk_gb(),
                "cannot shrink existing persisted Linux VM disk; recreate VM to apply smaller disk_gb"
            );
        }
    }

    set_status(
        state,
        VmPhase::Booting,
        "Preparing cloud-init configuration…",
        None,
        Some(version_label.clone()),
    );
    let cidata_disk = paths.instance_cidata_path();
    cloud_init::write_cidata_image(
        &cidata_disk,
        &format!("navix-ubuntu-{arch}"),
        "navix-ubuntu",
    )?;

    if stop_flag.load(Ordering::Acquire) {
        return Ok(());
    }
    let (desired_mounts, _) = plan_validated_mounts(&configured_mounts, &volume_mounts);
    let initial_shares = build_virtiofs_shares(&desired_mounts);
    {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        guard.published_shares = desired_mounts.keys().cloned().collect();
    }

    set_status(
        state,
        VmPhase::Booting,
        "Starting Ubuntu Server virtual machine…",
        None,
        Some(version_label.clone()),
    );

    let spec = VzVmSpec {
        root_disk: instance_disk,
        cidata_disk,
        efi_vars: paths.instance_efi_vars_path(),
        machine_id: paths.instance_machine_id_path(),
        boot_log: paths.boot_log_path.clone(),
        cpus: lm.clamped_cpus(),
        memory_mb: lm.clamped_memory_mb(),
        initial_shares,
    };
    let vm = Arc::new(VzHandle::start(&spec)?);

    {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        guard.vm = Some(Arc::clone(&vm));
    }

    set_status(
        state,
        VmPhase::Booting,
        "Waiting for Ubuntu guest agent (first boot may take ~20–40s)…",
        None,
        Some(version_label.clone()),
    );
    wait_for_guest_agent(&vm, &paths.boot_log_path, stop_flag)?;

    let (boot_mount_errors, _) = reconcile_mounts(&vm, state);
    {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        guard.status.mount_errors = boot_mount_errors;
        guard.status.boot_seq = guard.status.boot_seq.saturating_add(1);
    }

    if lm.docker {
        {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard.status.docker_installing = true;
            guard.status.docker_error = None;
        }
        set_status(
            state,
            VmPhase::Booting,
            "Setting up Docker Engine inside Ubuntu VM…",
            None,
            Some(version_label.clone()),
        );
        match enable_docker_and_bridge(&vm, paths, state) {
            Ok(()) => {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.status.docker_ready = true;
                guard.status.docker_installing = false;
                guard.status.docker_error = None;
            },
            Err(err) => {
                error!(error = %format!("{err:#}"), "Docker Engine setup failed inside Linux VM");
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.keep_alive_without_gui = false;
                guard.status.docker_ready = false;
                guard.status.docker_installing = false;
                guard.status.docker_error = Some(format!("{err:#}"));
            },
        }
    }

    set_status(
        state,
        VmPhase::Ready,
        "Ubuntu Server VM is ready",
        None,
        Some(version_label),
    );
    Ok(())
}

fn ensure_verified_ubuntu_base(
    lm: &LinuxMachine,
    paths: &VmPaths,
    arch: &str,
    state: &Arc<Mutex<DaemonState>>,
    stop_flag: &Arc<AtomicBool>,
) -> Result<(PathBuf, String)> {
    let base_path = paths.base_image_path(arch);
    if base_path.is_file() {
        set_status(
            state,
            VmPhase::Verifying,
            "Verifying Ubuntu Server image checksum…",
            None,
            None,
        );
        if let Some(version) = verify_or_purge_base_image(paths, arch)? {
            return Ok((base_path, version));
        }
    }

    set_status(
        state,
        VmPhase::Preparing,
        format!("Checking latest Ubuntu Server LTS ({arch}) release…"),
        None,
        None,
    );
    let desc = download::resolve_ubuntu_image(lm.custom_download_url())?;
    let downloaded_path = paths
        .storage_dir
        .join(format!("ubuntu-{}-{arch}.img", desc.version));

    let label = format!("Downloading Ubuntu Server {} ({arch})…", desc.version);
    set_status(
        state,
        VmPhase::Downloading,
        label.clone(),
        Some(DownloadProgress {
            downloaded_bytes: 0,
            total_bytes: None,
            bytes_per_sec: 0,
        }),
        Some(desc.version.clone()),
    );

    download::download_and_verify_resumable(
        &desc,
        paths,
        &downloaded_path,
        |progress| {
            set_status(
                state,
                VmPhase::Downloading,
                label.clone(),
                Some(progress),
                Some(desc.version.clone()),
            );
        },
        || stop_flag.load(Ordering::Acquire),
    )?;

    set_status(
        state,
        VmPhase::Converting,
        "Preparing sparse Ubuntu base image…",
        None,
        Some(desc.version.clone()),
    );
    let min_bytes = u64::from(MIN_VM_DISK_GB) * 1024 * 1024 * 1024;
    let tmp_raw = base_path.with_extension("raw.tmp");
    if qcow2::is_qcow2(&downloaded_path)? {
        qcow2::convert_qcow2_to_sparse_raw_cancellable(
            &downloaded_path,
            &tmp_raw,
            min_bytes,
            |done, total| {
                set_status(
                    state,
                    VmPhase::Converting,
                    "Preparing sparse Ubuntu base image…",
                    Some(DownloadProgress {
                        downloaded_bytes: done,
                        total_bytes: Some(total),
                        bytes_per_sec: 0,
                    }),
                    Some(desc.version.clone()),
                );
            },
            || stop_flag.load(Ordering::Acquire),
        )?;
        let _ = fs::remove_file(&downloaded_path);
    } else {
        fs::rename(&downloaded_path, &tmp_raw)?;
        let f = OpenOptions::new().write(true).open(&tmp_raw)?;
        if f.metadata()?.len() < min_bytes {
            f.set_len(min_bytes)?;
        }
    }

    set_status(
        state,
        VmPhase::Verifying,
        "Computing base image checksum…",
        None,
        Some(desc.version.clone()),
    );
    let base_sha256 =
        compute_file_sha256_cancellable(&tmp_raw, || stop_flag.load(Ordering::Acquire))?;
    fs::rename(&tmp_raw, &base_path)?;
    fs::write(paths.base_checksum_path(arch), format!("{base_sha256}\n"))?;

    let disk_file = base_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("ubuntu-base.raw")
        .to_owned();
    let mut registry = ImageRegistry::load(&paths.storage_dir);
    registry.images.insert(
        ImageRegistry::key(arch),
        DownloadedImage {
            version: desc.version.clone(),
            arch: arch.to_owned(),
            disk_file,
            source_url: desc.url,
            base_sha256,
        },
    );
    registry.save(&paths.storage_dir)?;

    Ok((base_path, desc.version))
}

fn enable_docker_and_bridge(
    vm: &Arc<VzHandle>,
    paths: &VmPaths,
    state: &Arc<Mutex<DaemonState>>,
) -> Result<()> {
    let mut vsock = vm
        .connect_vsock(GUEST_VSOCK_PORT)
        .context("failed to connect to guest agent for Docker setup")?;
    write_json(&mut vsock, &json!({"op": "setup_docker"}))?;
    let reply: Value = read_json(&mut vsock).context("guest agent closed during Docker setup")?;
    if reply.get("ok").and_then(Value::as_bool) != Some(true) {
        let msg = reply
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("Docker setup failed inside VM");
        bail!("{msg}");
    }

    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    if guard.docker_bridge.is_none() {
        let bridge = start_docker_bridge(Arc::clone(vm), paths.docker_socket_path.clone())?;
        guard.docker_bridge = Some(bridge);
    }
    Ok(())
}

fn disable_docker_bridge(state: &Arc<Mutex<DaemonState>>) {
    let bridge = state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .docker_bridge
        .take();
    if let Some(b) = bridge {
        b.stop_and_remove();
    }
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    guard.keep_alive_without_gui = false;
    guard.status.docker_ready = false;
    guard.status.docker_installing = false;
    guard.status.docker_error = None;
}

fn start_docker_bridge(vm: Arc<VzHandle>, socket_path: PathBuf) -> Result<DockerBridgeHandle> {
    if let Some(parent) = socket_path.parent() {
        ensure_private_dir(parent)?;
    }
    let _ = fs::remove_file(&socket_path);
    let listener = UnixListener::bind(&socket_path).with_context(|| {
        format!(
            "failed to bind macOS Docker bridge socket at {}",
            socket_path.display()
        )
    })?;
    restrict_socket_permissions(&socket_path);
    listener.set_nonblocking(true)?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_c = Arc::clone(&stop);

    thread::Builder::new()
        .name("linux-vm-docker-bridge".to_owned())
        .spawn(move || {
            while !stop_c.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((client, _)) => {
                        let _ = client.set_nonblocking(false);
                        let vm_c = Arc::clone(&vm);
                        thread::spawn(move || proxy_docker_connection(client, vm_c));
                    },
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(20));
                    },
                    Err(_) => {
                        thread::sleep(Duration::from_millis(50));
                    },
                }
            }
            // The owning DockerBridgeHandle removes the socket path
            // synchronously so an old bridge thread can never unlink a path
            // rebound by a restarted daemon.
        })?;

    Ok(DockerBridgeHandle { stop, socket_path })
}

fn proxy_docker_connection(client: UnixStream, vm: Arc<VzHandle>) {
    let Ok(mut vsock) = vm.connect_vsock(GUEST_VSOCK_PORT) else {
        return;
    };
    if write_json(&mut vsock, &json!({"op": "docker_proxy"})).is_err() {
        return;
    }
    match read_json::<_, Value>(&mut vsock) {
        Ok(reply) if reply.get("ok").and_then(Value::as_bool) == Some(true) => {},
        _ => return,
    }

    let Ok(mut unix_reader) = client.try_clone() else {
        return;
    };
    let mut unix_writer = client;
    let vsock = Arc::new(vsock);
    let vsock_fd = vsock.raw_fd();

    let vsock_tx = Arc::clone(&vsock);
    let tx = thread::spawn(move || {
        let mut buf = [0u8; 32768];
        let mut out = RawFdIo(vsock_fd);
        while let Ok(n) = unix_reader.read(&mut buf) {
            if n == 0 || out.write_all(&buf[..n]).is_err() {
                break;
            }
        }
        unsafe {
            libc::shutdown(vsock_tx.raw_fd(), libc::SHUT_WR);
        }
    });

    let mut buf = [0u8; 32768];
    let mut inp = RawFdIo(vsock_fd);
    while let Ok(n) = inp.read(&mut buf) {
        if n == 0 || unix_writer.write_all(&buf[..n]).is_err() {
            break;
        }
    }
    let _ = unix_writer.shutdown(std::net::Shutdown::Both);
    vsock.shutdown_both();
    let _ = tx.join();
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
                "Ubuntu Server VM exited unexpectedly during boot ({}).{}",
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
        "timed out waiting for guest agent inside Ubuntu Server VM ({}).{}",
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

/// Deterministic content-addressed VirtioFS share key for an immutable mount
/// identity `(host, guest, read_only)`. Any change produces a distinct key so
/// reconciliation deletes the old mount and creates a new one.
pub fn mount_share_key(m: &MountEntrySpec) -> String {
    let mut hasher = Sha256::new();
    hasher.update(m.host.as_bytes());
    hasher.update([0u8]);
    hasher.update(m.guest.as_bytes());
    hasher.update([0u8, u8::from(m.read_only)]);
    let digest = hex_lower(&hasher.finalize());
    format!("m_{}", &digest[..16])
}

fn normalize_guest_mount_path(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if !raw.starts_with('/') {
        return None;
    }
    let mut parts = Vec::new();
    for part in raw.split('/') {
        match part {
            "" | "." => {},
            ".." => return None,
            part => parts.push(part),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(format!("/{}", parts.join("/")))
    }
}

/// Validates configured host folders and removable volumes individually.
/// Invalid mounts (missing path, file instead of folder, invalid/duplicate VM
/// path) are skipped with human-readable error messages so valid mounts continue.
pub fn plan_validated_mounts(
    configured: &[MountEntrySpec],
    volumes: &[MountEntrySpec],
) -> (BTreeMap<String, MountEntrySpec>, Vec<String>) {
    let mut desired = BTreeMap::new();
    let mut errors = Vec::new();
    let mut seen_guests = BTreeMap::<String, ()>::new();

    for m in configured {
        let host_raw = m.host.trim();
        let guest_raw = m.guest.trim();
        if host_raw.is_empty() || guest_raw.is_empty() {
            errors.push("Skipped mount with empty host or VM path".to_owned());
            continue;
        }
        let Some(guest) = normalize_guest_mount_path(guest_raw) else {
            errors.push(format!(
                "Mount '{host_raw} -> {guest_raw}' skipped: VM path must be an absolute non-root folder path without '.' or '..' segments"
            ));
            continue;
        };
        if seen_guests.contains_key(&guest) {
            errors.push(format!(
                "Mount '{host_raw} -> {guest_raw}' skipped: duplicate VM mount path"
            ));
            continue;
        }
        let host_path = expand_tilde(host_raw);
        if !host_path.exists() {
            errors.push(format!(
                "Mount '{host_raw} -> {guest}' skipped: host folder does not exist"
            ));
            continue;
        }
        if !host_path.is_dir() {
            errors.push(format!(
                "Mount '{host_raw} -> {guest}' skipped: only folders can be mounted (not files)"
            ));
            continue;
        }
        let canonical_host = host_path
            .canonicalize()
            .unwrap_or(host_path)
            .to_string_lossy()
            .into_owned();
        let normalized = MountEntrySpec {
            host: canonical_host,
            guest: guest.clone(),
            read_only: m.read_only,
        };
        seen_guests.insert(guest, ());
        desired.insert(mount_share_key(&normalized), normalized);
    }

    for m in volumes {
        let Some(guest) = normalize_guest_mount_path(m.guest.trim()) else {
            continue;
        };
        if seen_guests.contains_key(&guest) {
            continue;
        }
        let host_path = expand_tilde(m.host.trim());
        if !host_path.is_dir() {
            continue;
        }
        let normalized = MountEntrySpec {
            host: host_path.to_string_lossy().into_owned(),
            guest: guest.clone(),
            read_only: m.read_only,
        };
        seen_guests.insert(guest, ());
        desired.insert(mount_share_key(&normalized), normalized);
    }

    (desired, errors)
}

/// Computes `(removed_keys, added_keys)` between previously applied mounts and
/// desired mounts. Identical entries stay untouched; modified entries appear in
/// both `removed_keys` and `added_keys` so they are deleted then recreated.
pub fn diff_mount_states(
    applied: &BTreeMap<String, MountEntrySpec>,
    desired: &BTreeMap<String, MountEntrySpec>,
) -> (Vec<String>, Vec<String>) {
    let removed = applied
        .keys()
        .filter(|k| !desired.contains_key(*k))
        .cloned()
        .collect();
    let added = desired
        .keys()
        .filter(|k| !applied.contains_key(*k))
        .cloned()
        .collect();
    (removed, added)
}

fn build_virtiofs_shares(
    desired: &BTreeMap<String, MountEntrySpec>,
) -> Vec<(String, PathBuf, bool)> {
    desired
        .iter()
        .map(|(key, m)| (key.clone(), PathBuf::from(&m.host), m.read_only))
        .collect()
}

fn send_unmount_mounts(vm: &VzHandle, guests: Vec<String>) -> Result<()> {
    if guests.is_empty() {
        return Ok(());
    }
    let mut vsock = vm.connect_vsock(GUEST_VSOCK_PORT).map_err(|err| {
        anyhow::anyhow!("guest agent unavailable while unmounting old mounts: {err:#}")
    })?;
    vsock.set_timeouts(Some(Duration::from_secs(10)), Some(Duration::from_secs(5)));
    let req = json!({
        "op": "unmount_mounts",
        "guests": guests,
    });
    write_json(&mut vsock, &req)
        .map_err(|err| anyhow::anyhow!("failed to send unmount request: {err:#}"))?;
    let reply: Value =
        read_json(&mut vsock).context("guest agent closed connection during unmount")?;
    if reply.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(())
    } else {
        let msg = reply
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("guest rejected unmount");
        bail!("{msg}")
    }
}

fn reconcile_mounts(vm: &VzHandle, state: &Arc<Mutex<DaemonState>>) -> (Vec<String>, bool) {
    let _reconcile_guard = MOUNT_RECONCILE_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let (configured, volumes, prev_applied, published_shares) = {
        let guard = state.lock().unwrap_or_else(|e| e.into_inner());
        (
            guard.configured_mounts.clone(),
            guard.volume_mounts.clone(),
            guard.applied_mounts.clone(),
            guard.published_shares.clone(),
        )
    };
    let (desired, mut errors) = plan_validated_mounts(&configured, &volumes);
    for err in &errors {
        error!(error = %err, "Linux VM mount validation failed");
    }
    let desired_share_keys: BTreeSet<String> = desired.keys().cloned().collect();
    let shares_changed = published_shares != desired_share_keys;

    // Step 1: Unmount removed or replaced mounts first. Updating the VirtioFS
    // directory share replaces the guest FUSE tree, so when shares change we
    // refresh all previously bound mounts to avoid dangling guest entries.
    let (removed_keys, _) = diff_mount_states(&prev_applied, &desired);
    let guests_to_unmount: Vec<String> = if shares_changed {
        prev_applied.values().map(|m| m.guest.clone()).collect()
    } else {
        removed_keys
            .iter()
            .filter_map(|k| prev_applied.get(k).map(|m| m.guest.clone()))
            .collect()
    };
    if let Err(err) = send_unmount_mounts(vm, guests_to_unmount) {
        let msg = format!("Failed to unmount old mounts in VM: {err:#}");
        error!(error = %msg, "Linux VM unmount failed");
        errors.push(msg);
        return (errors, false);
    }
    {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        if shares_changed {
            guard.applied_mounts.clear();
        } else {
            for key in &removed_keys {
                guard.applied_mounts.remove(key);
            }
        }
    }

    // Step 2: Publish the desired VirtioFS shares only when their key set
    // changed. Re-publishing unchanged shares invalidates existing mounts.
    if shares_changed {
        let shares = build_virtiofs_shares(&desired);
        if let Err(err) = vm.update_shares(&shares) {
            let msg = format!("Failed to update shared folders in VM: {err:#}");
            error!(error = %msg, "VirtioFS share update failed");
            errors.push(msg);
            return (errors, false);
        }
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        guard.published_shares = desired_share_keys;
    }

    let (_, added_keys) = {
        let guard = state.lock().unwrap_or_else(|e| e.into_inner());
        diff_mount_states(&guard.applied_mounts, &desired)
    };

    // Step 3: Create (mount) every newly added or replaced mount individually.
    let mut completed = true;
    if !added_keys.is_empty() {
        let entries: Vec<Value> = added_keys
            .iter()
            .filter_map(|key| {
                let m = desired.get(key)?;
                Some(json!({
                    "key": key,
                    "host": m.host,
                    "guest": m.guest,
                    "read_only": m.read_only,
                }))
            })
            .collect();
        match vm.connect_vsock(GUEST_VSOCK_PORT) {
            Ok(mut vsock) => {
                vsock.set_timeouts(Some(Duration::from_secs(15)), Some(Duration::from_secs(5)));
                let req = json!({
                    "op": "mount_mounts",
                    "mounts": entries,
                });
                if let Err(err) = write_json(&mut vsock, &req) {
                    let msg = format!("Failed to send mounts to Linux VM: {err:#}");
                    error!(error = %msg, "Linux VM mount request failed");
                    errors.push(msg);
                    completed = false;
                } else if let Ok(reply) = read_json::<_, Value>(&mut vsock) {
                    if let Some(mounted) = reply.get("mounted").and_then(Value::as_array) {
                        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                        for key_val in mounted {
                            if let Some(key) = key_val.as_str()
                                && let Some(spec) = desired.get(key)
                            {
                                guard.applied_mounts.insert(key.to_owned(), spec.clone());
                            }
                        }
                    }
                    if let Some(arr) = reply.get("errors").and_then(Value::as_array) {
                        for item in arr {
                            if let Some(s) = item.as_str() {
                                error!(error = %s, "Linux VM guest mount failed");
                                errors.push(s.to_owned());
                            }
                        }
                    }
                } else {
                    let msg = "Linux VM guest agent closed connection during mount".to_owned();
                    error!(error = %msg, "Linux VM mount reply failed");
                    errors.push(msg);
                    completed = false;
                }
            },
            Err(err) => {
                let msg = format!("Guest agent unavailable for mount sync: {err:#}");
                error!(error = %msg, "Linux VM mount connect failed");
                errors.push(msg);
                completed = false;
            },
        }
    }

    (errors, completed)
}

#[allow(clippy::too_many_arguments)]
fn handle_client(
    mut stream: UnixStream,
    conf_path: &str,
    paths: &VmPaths,
    state: Arc<Mutex<DaemonState>>,
    boot_in_progress: Arc<AtomicBool>,
    boot_handle: Arc<Mutex<Option<thread::JoinHandle<()>>>>,
    watched_ppid: Arc<AtomicU32>,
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
        DaemonRequest::AdoptParent { pid } => {
            let adopted = {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                if guard.shutting_down || stop_flag.load(Ordering::Acquire) {
                    false
                } else {
                    watched_ppid.store(pid, Ordering::Release);
                    guard.exit_after_download = false;
                    true
                }
            };
            if adopted {
                let _ = write_json(&mut stream, &DaemonResponse::ok());
            } else {
                let _ = write_json(
                    &mut stream,
                    &DaemonResponse::err("Linux VM daemon is shutting down"),
                );
            }
        },
        DaemonRequest::Retry => {
            let stale_vm = {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                if guard.status.state == VmPhase::Error {
                    let stale = guard.vm.take();
                    guard.exit_after_download = false;
                    guard.status.state = VmPhase::Preparing;
                    guard.status.message = "Retrying Ubuntu Server VM startup…".to_owned();
                    guard.status.error = None;
                    guard.status.progress = None;
                    Some(stale)
                } else {
                    None
                }
            };
            if let Some(stale) = stale_vm {
                if let Some(vm) = stale {
                    vm.shutdown();
                }
                spawn_boot_worker(
                    conf_path.to_owned(),
                    paths.clone(),
                    Arc::clone(&state),
                    Arc::clone(&boot_in_progress),
                    Arc::clone(&stop_flag),
                    Arc::clone(&boot_handle),
                );
            }
            let _ = write_json(&mut stream, &DaemonResponse::ok());
        },
        DaemonRequest::SyncMounts { mounts } => {
            let ready_vm = {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.configured_mounts = mounts;
                if guard.status.state == VmPhase::Ready {
                    guard.vm.clone()
                } else {
                    None
                }
            };
            let mut resp = DaemonResponse::ok();
            if let Some(vm) = ready_vm {
                resp.mount_errors = reconcile_mounts(&vm, &state).0;
            }
            let _ = write_json(&mut stream, &resp);
        },
        DaemonRequest::SetupDocker { enable } => {
            if !enable {
                disable_docker_bridge(&state);
                let _ = write_json(&mut stream, &DaemonResponse::ok());
                return;
            }
            let vm = {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                let vm = guard.vm.clone();
                if vm.is_some() {
                    guard.keep_alive_without_gui = true;
                    guard.status.docker_installing = true;
                    guard.status.docker_error = None;
                }
                vm
            };
            let Some(vm) = vm else {
                let _ = write_json(&mut stream, &DaemonResponse::err("Linux VM is not running"));
                return;
            };
            match enable_docker_and_bridge(&vm, paths, &state) {
                Ok(()) => {
                    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                    guard.status.docker_ready = true;
                    guard.status.docker_installing = false;
                    guard.status.docker_error = None;
                    drop(guard);
                    let _ = write_json(&mut stream, &DaemonResponse::ok());
                },
                Err(err) => {
                    let msg = format!("{err:#}");
                    error!(error = %msg, "Docker Engine setup request failed");
                    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                    guard.keep_alive_without_gui = false;
                    guard.status.docker_ready = false;
                    guard.status.docker_installing = false;
                    guard.status.docker_error = Some(msg.clone());
                    drop(guard);
                    let _ = write_json(&mut stream, &DaemonResponse::err(msg));
                },
            }
        },
        DaemonRequest::OpenPty {
            cols,
            rows,
            cwd,
            term,
            colorterm,
        } => {
            let vm = {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.exit_after_download = false;
                guard.vm.clone()
            };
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
        DaemonRequest::CopyToVm {
            guest_path,
            src_name,
            src_is_dir,
            force,
        } => {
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
            let agent_req = json!({
                "op": "copy_to_vm",
                "guest_path": guest_path,
                "src_name": src_name,
                "src_is_dir": src_is_dir,
                "force": force,
            });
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
            let mut completed = false;
            while let Ok(Some(chunk)) = read_frame(&mut stream) {
                let done = chunk.is_empty();
                if write_frame(&mut vsock, &chunk).is_err() {
                    break;
                }
                if done {
                    completed = true;
                    break;
                }
            }
            if !completed {
                // Unblock the guest's reader/feeder on an aborted upload so it
                // returns an error instead of hanging forever.
                let _ = write_frame(&mut vsock, &[]);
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
        DaemonRequest::CopyFromVm {
            guest_path,
            exclude_dirs,
            include_git,
        } => {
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
            let agent_req = json!({
                "op": "copy_from_vm",
                "guest_path": guest_path,
                "exclude_dirs": exclude_dirs,
                "include_git": include_git,
            });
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
                    resp.src_name = reply
                        .get("src_name")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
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
            let mut stream_completed = false;
            while let Ok(Some(chunk)) = read_frame(&mut vsock) {
                let done = chunk.is_empty();
                if write_frame(&mut stream, &chunk).is_err() {
                    break;
                }
                if done {
                    stream_completed = true;
                    break;
                }
            }
            if stream_completed {
                match read_json::<_, Value>(&mut vsock) {
                    Ok(reply) if reply.get("ok").and_then(Value::as_bool) == Some(true) => {
                        let _ = write_json(&mut stream, &DaemonResponse::ok());
                    },
                    Ok(reply) => {
                        let msg = reply
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("copy from VM failed in guest");
                        let _ = write_json(&mut stream, &DaemonResponse::err(msg));
                    },
                    Err(err) => {
                        let _ = write_json(&mut stream, &DaemonResponse::err(err.to_string()));
                    },
                }
            }
        },
        DaemonRequest::Shutdown {
            cleanup_instance,
            allow_download_finish,
        } => {
            let defer_for_download = {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                if !guard.shutting_down {
                    guard.cleanup_instance_on_exit = cleanup_instance;
                    guard.persist_vm = !cleanup_instance;
                } else if cleanup_instance {
                    guard.cleanup_instance_on_exit = true;
                    guard.persist_vm = false;
                }
                if allow_download_finish && guard.status.state.is_downloading() {
                    guard.exit_after_download = true;
                    true
                } else {
                    guard.shutting_down = true;
                    guard.status.state = VmPhase::Stopping;
                    guard.status.message = "Shutting down Linux VM…".to_owned();
                    false
                }
            };
            let _ = write_json(&mut stream, &DaemonResponse::ok());
            if !defer_for_download {
                stop_flag.store(true, Ordering::Release);
            }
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
