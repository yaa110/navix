use std::{
    fs,
    io::{self, Read, Write},
    os::fd::RawFd,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchQueueAttr};
use objc2::{AnyThread, msg_send, rc::Retained};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSError, NSProcessInfo, NSString, NSURL};
use objc2_virtualization::{
    VZBootLoader, VZDirectoryShare, VZDirectorySharingDeviceConfiguration,
    VZDiskImageStorageDeviceAttachment, VZEFIBootLoader, VZEFIVariableStore,
    VZEFIVariableStoreInitializationOptions, VZEntropyDeviceConfiguration,
    VZFileSerialPortAttachment, VZGenericMachineIdentifier, VZGenericPlatformConfiguration,
    VZMemoryBalloonDeviceConfiguration, VZMultipleDirectoryShare, VZNATNetworkDeviceAttachment,
    VZNetworkDeviceAttachment, VZNetworkDeviceConfiguration, VZPlatformConfiguration,
    VZSerialPortAttachment, VZSerialPortConfiguration, VZSharedDirectory,
    VZSocketDeviceConfiguration, VZStorageDeviceAttachment, VZStorageDeviceConfiguration,
    VZVirtioBlockDeviceConfiguration, VZVirtioConsoleDeviceSerialPortConfiguration,
    VZVirtioEntropyDeviceConfiguration, VZVirtioFileSystemDevice,
    VZVirtioFileSystemDeviceConfiguration, VZVirtioNetworkDeviceConfiguration,
    VZVirtioSocketConnection, VZVirtioSocketDevice, VZVirtioSocketDeviceConfiguration,
    VZVirtioTraditionalMemoryBalloonDeviceConfiguration, VZVirtualMachine,
    VZVirtualMachineConfiguration, VZVirtualMachineState,
};

pub const VIRTIOFS_TAG: &str = "navix-mounts";

pub struct VzVmSpec {
    pub root_disk: PathBuf,
    pub cidata_disk: PathBuf,
    pub efi_vars: PathBuf,
    pub machine_id: PathBuf,
    pub boot_log: PathBuf,
    pub cpus: u32,
    pub memory_mb: u64,
    pub initial_shares: Vec<(String, PathBuf, bool)>,
}

/// Active `VZVirtioSocketConnection` wrapper implementing `Read + Write`.
/// Retains the ObjC connection object so Apple's framework keeps the channel open.
pub struct VsockStream {
    _conn: Retained<VZVirtioSocketConnection>,
    fd: RawFd,
}

unsafe impl Send for VsockStream {}
unsafe impl Sync for VsockStream {}

impl VsockStream {
    pub fn raw_fd(&self) -> RawFd {
        self.fd
    }

    pub fn shutdown_both(&self) {
        unsafe {
            libc::shutdown(self.fd, libc::SHUT_RDWR);
        }
    }

    pub fn set_timeouts(&self, read_timeout: Option<Duration>, write_timeout: Option<Duration>) {
        if let Some(d) = read_timeout {
            set_socket_timeout(self.fd, libc::SO_RCVTIMEO, d);
        }
        if let Some(d) = write_timeout {
            set_socket_timeout(self.fd, libc::SO_SNDTIMEO, d);
        }
    }
}

fn set_socket_timeout(fd: RawFd, opt: libc::c_int, dur: Duration) {
    let tv = libc::timeval {
        tv_sec: dur.as_secs() as libc::time_t,
        tv_usec: dur.subsec_micros() as libc::suseconds_t,
    };
    unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            opt,
            (&raw const tv).cast(),
            std::mem::size_of::<libc::timeval>() as libc::socklen_t,
        );
    }
}

impl Read for VsockStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let n = unsafe { libc::read(self.fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n >= 0 {
                return Ok(n as usize);
            }
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                return Err(err);
            }
        }
    }
}

impl Write for VsockStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        loop {
            let n = unsafe { libc::write(self.fd, buf.as_ptr().cast(), buf.len()) };
            if n >= 0 {
                return Ok(n as usize);
            }
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                return Err(err);
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Wrapper for calling VZ APIs exclusively on the VM's serial `DispatchQueue`.
pub struct VzHandle {
    vm: Retained<VZVirtualMachine>,
    queue: dispatch2::DispatchRetained<DispatchQueue>,
}

unsafe impl Send for VzHandle {}
unsafe impl Sync for VzHandle {}

impl VzHandle {
    pub fn start(spec: &VzVmSpec) -> Result<Self> {
        let major_ver = NSProcessInfo::processInfo()
            .operatingSystemVersion()
            .majorVersion;
        if major_ver < 13 {
            bail!(
                "Linux Machine requires macOS 13 (Ventura) or newer (detected macOS {major_ver})"
            );
        }
        let supported = unsafe { VZVirtualMachine::isSupported() };
        if !supported {
            bail!(
                "Apple Virtualization.framework is not supported on this Mac or macOS version (macOS 13+ required)"
            );
        }

        let config = build_configuration(spec)?;
        let queue = DispatchQueue::new("run.navix.linux-vm", DispatchQueueAttr::SERIAL);
        let queue_ptr: *const DispatchQueue = &*queue;

        let vm: Retained<VZVirtualMachine> = unsafe {
            let alloc = VZVirtualMachine::alloc();
            msg_send![alloc, initWithConfiguration: &*config, queue: queue_ptr]
        };

        let (tx, rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let vm_ptr = (&*vm) as *const VZVirtualMachine as usize;
        queue.exec_sync(move || {
            let vm_ref = unsafe { &*(vm_ptr as *const VZVirtualMachine) };
            let block = RcBlock::new(move |err: *mut NSError| {
                let res = if err.is_null() {
                    Ok(())
                } else {
                    let ns_err = unsafe { &*err };
                    Err(format_ns_error(ns_err))
                };
                let _ = tx.send(res);
            });
            unsafe {
                vm_ref.startWithCompletionHandler(&block);
            }
        });

        match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(Ok(())) => Ok(Self { vm, queue }),
            Ok(Err(msg)) => bail!("failed to start Linux VM: {msg}"),
            Err(_) => bail!("timed out waiting for Virtualization.framework to start VM"),
        }
    }

    pub fn is_running(&self) -> bool {
        let vm_ptr = (&*self.vm) as *const VZVirtualMachine as usize;
        let mut running = false;
        self.queue.exec_sync(|| {
            let vm_ref = unsafe { &*(vm_ptr as *const VZVirtualMachine) };
            let state = unsafe { vm_ref.state() };
            running =
                state == VZVirtualMachineState::Running || state == VZVirtualMachineState::Starting;
        });
        running
    }

    /// Dynamically updates the active `VZMultipleDirectoryShare` on the running VM.
    pub fn update_shares(&self, shares: &[(String, PathBuf, bool)]) -> Result<()> {
        let vm_ptr = (&*self.vm) as *const VZVirtualMachine as usize;
        let mut result: Result<()> = Ok(());
        self.queue.exec_sync(|| {
            result = (|| {
                let vm_ref = unsafe { &*(vm_ptr as *const VZVirtualMachine) };
                let devices = unsafe { vm_ref.directorySharingDevices() };
                let Some(dev) = devices.firstObject() else {
                    bail!("VM has no VirtioFS directory sharing device attached");
                };
                let fs_dev: Retained<VZVirtioFileSystemDevice> = dev.downcast().map_err(|_| {
                    anyhow!("directory sharing device is not VZVirtioFileSystemDevice")
                })?;
                let multi = build_multiple_directory_share(shares)?;
                let share_ref: &VZDirectoryShare = &multi;
                unsafe {
                    fs_dev.setShare(Some(share_ref));
                }
                Ok(())
            })();
        });
        result
    }

    /// Opens a vsock stream to `port` inside the guest VM.
    pub fn connect_vsock(&self, port: u32) -> Result<VsockStream> {
        let vm_ptr = (&*self.vm) as *const VZVirtualMachine as usize;
        let (tx, rx) = mpsc::sync_channel::<Result<VsockStream, String>>(1);

        self.queue.exec_sync(move || {
            let vm_ref = unsafe { &*(vm_ptr as *const VZVirtualMachine) };
            let devices = unsafe { vm_ref.socketDevices() };
            let Some(dev) = devices.firstObject() else {
                let _ = tx.send(Err("VM has no virtio-vsock device".to_owned()));
                return;
            };
            let Ok(sock_dev) = dev.downcast::<VZVirtioSocketDevice>() else {
                let _ = tx.send(Err("socket device is not VZVirtioSocketDevice".to_owned()));
                return;
            };
            let block = RcBlock::new(
                move |conn: *mut VZVirtioSocketConnection, err: *mut NSError| {
                    if !err.is_null() {
                        let ns_err = unsafe { &*err };
                        let _ = tx.send(Err(format_ns_error(ns_err)));
                        return;
                    }
                    if conn.is_null() {
                        let _ = tx.send(Err("vsock connection returned null".to_owned()));
                        return;
                    }
                    let retained = unsafe { Retained::retain(conn) };
                    let Some(retained) = retained else {
                        let _ = tx.send(Err("failed to retain vsock connection".to_owned()));
                        return;
                    };
                    let fd = unsafe { retained.fileDescriptor() };
                    if fd < 0 {
                        let _ = tx.send(Err("vsock returned invalid file descriptor".to_owned()));
                        return;
                    }
                    let _ = tx.send(Ok(VsockStream {
                        _conn: retained,
                        fd,
                    }));
                },
            );
            unsafe {
                sock_dev.connectToPort_completionHandler(port, &block);
            }
        });

        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(stream)) => Ok(stream),
            Ok(Err(msg)) => bail!("{msg}"),
            Err(_) => bail!("timed out connecting to guest vsock port {port}"),
        }
    }

    /// Requests a graceful ACPI shutdown and falls back to forced stop after timeout.
    pub fn shutdown(&self) {
        let vm_ptr = (&*self.vm) as *const VZVirtualMachine as usize;
        let mut requested = false;
        self.queue.exec_sync(|| {
            let vm_ref = unsafe { &*(vm_ptr as *const VZVirtualMachine) };
            let state = unsafe { vm_ref.state() };
            if state != VZVirtualMachineState::Stopped {
                let _ = unsafe { vm_ref.requestStopWithError() };
                requested = true;
            }
        });
        if !requested {
            return;
        }

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if !self.is_running() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        let (tx, rx) = mpsc::sync_channel::<()>(1);
        self.queue.exec_sync(move || {
            let vm_ref = unsafe { &*(vm_ptr as *const VZVirtualMachine) };
            if unsafe { vm_ref.state() } == VZVirtualMachineState::Stopped {
                let _ = tx.send(());
                return;
            }
            let block = RcBlock::new(move |_err: *mut NSError| {
                let _ = tx.send(());
            });
            unsafe {
                vm_ref.stopWithCompletionHandler(&block);
            }
        });
        let _ = rx.recv_timeout(Duration::from_secs(3));
    }
}

fn build_configuration(spec: &VzVmSpec) -> Result<Retained<VZVirtualMachineConfiguration>> {
    let config = unsafe { VZVirtualMachineConfiguration::new() };

    let min_cpus = unsafe { VZVirtualMachineConfiguration::minimumAllowedCPUCount() };
    let max_cpus = unsafe { VZVirtualMachineConfiguration::maximumAllowedCPUCount() };
    let cpus = (spec.cpus as usize).clamp(min_cpus, max_cpus);
    unsafe { config.setCPUCount(cpus) };

    let min_mem = unsafe { VZVirtualMachineConfiguration::minimumAllowedMemorySize() };
    let max_mem = unsafe { VZVirtualMachineConfiguration::maximumAllowedMemorySize() };
    let requested_mem = spec.memory_mb.saturating_mul(1024 * 1024);
    let memory = requested_mem.clamp(min_mem, max_mem);
    unsafe { config.setMemorySize(memory) };

    // UEFI boot loader with persistent NVRAM variable store.
    if let Some(parent) = spec.efi_vars.parent() {
        fs::create_dir_all(parent)?;
    }
    let efi_url = path_to_nsurl(&spec.efi_vars, false);
    let var_store = if spec.efi_vars.is_file() {
        unsafe { VZEFIVariableStore::initWithURL(VZEFIVariableStore::alloc(), &efi_url) }
    } else {
        unsafe {
            VZEFIVariableStore::initCreatingVariableStoreAtURL_options_error(
                VZEFIVariableStore::alloc(),
                &efi_url,
                VZEFIVariableStoreInitializationOptions::AllowOverwrite,
            )
        }
        .map_err(|err| {
            anyhow!(
                "failed to create EFI variable store: {}",
                format_ns_error(&err)
            )
        })?
    };
    let boot_loader = unsafe { VZEFIBootLoader::new() };
    unsafe { boot_loader.setVariableStore(Some(&var_store)) };
    let boot_loader_base: &VZBootLoader = &boot_loader;
    unsafe { config.setBootLoader(Some(boot_loader_base)) };

    // Generic platform with stable machine identifier.
    let platform = unsafe { VZGenericPlatformConfiguration::new() };
    let machine_id = load_or_create_machine_id(&spec.machine_id)?;
    unsafe { platform.setMachineIdentifier(&machine_id) };
    let platform_base: &VZPlatformConfiguration = &platform;
    unsafe { config.setPlatform(platform_base) };

    // Storage: root disk (rw) + cloud-init NoCloud seed disk (ro).
    let root_url = path_to_nsurl(&spec.root_disk, false);
    let root_attach = unsafe {
        VZDiskImageStorageDeviceAttachment::initWithURL_readOnly_error(
            VZDiskImageStorageDeviceAttachment::alloc(),
            &root_url,
            false,
        )
    }
    .map_err(|err| {
        anyhow!(
            "failed to attach root disk `{}`: {}",
            spec.root_disk.display(),
            format_ns_error(&err)
        )
    })?;
    let root_attach_base: &VZStorageDeviceAttachment = &root_attach;
    let root_dev = unsafe {
        VZVirtioBlockDeviceConfiguration::initWithAttachment(
            VZVirtioBlockDeviceConfiguration::alloc(),
            root_attach_base,
        )
    };

    let cidata_url = path_to_nsurl(&spec.cidata_disk, false);
    let cidata_attach = unsafe {
        VZDiskImageStorageDeviceAttachment::initWithURL_readOnly_error(
            VZDiskImageStorageDeviceAttachment::alloc(),
            &cidata_url,
            true,
        )
    }
    .map_err(|err| {
        anyhow!(
            "failed to attach cloud-init seed disk: {}",
            format_ns_error(&err)
        )
    })?;
    let cidata_attach_base: &VZStorageDeviceAttachment = &cidata_attach;
    let cidata_dev = unsafe {
        VZVirtioBlockDeviceConfiguration::initWithAttachment(
            VZVirtioBlockDeviceConfiguration::alloc(),
            cidata_attach_base,
        )
    };

    let storage_devices: Retained<NSArray<VZStorageDeviceConfiguration>> = NSArray::from_slice(&[
        &root_dev as &VZStorageDeviceConfiguration,
        &cidata_dev as &VZStorageDeviceConfiguration,
    ]);
    unsafe { config.setStorageDevices(&storage_devices) };

    // NAT networking (host internet & network access by default).
    let net_dev = unsafe { VZVirtioNetworkDeviceConfiguration::new() };
    let nat_attach = unsafe { VZNATNetworkDeviceAttachment::new() };
    let nat_base: &VZNetworkDeviceAttachment = &nat_attach;
    unsafe { net_dev.setAttachment(Some(nat_base)) };
    let net_devices: Retained<NSArray<VZNetworkDeviceConfiguration>> =
        NSArray::from_slice(&[&net_dev as &VZNetworkDeviceConfiguration]);
    unsafe { config.setNetworkDevices(&net_devices) };

    // Entropy device.
    let entropy = unsafe { VZVirtioEntropyDeviceConfiguration::new() };
    let entropy_devices: Retained<NSArray<VZEntropyDeviceConfiguration>> =
        NSArray::from_slice(&[&entropy as &VZEntropyDeviceConfiguration]);
    unsafe { config.setEntropyDevices(&entropy_devices) };

    // Memory balloon device.
    let balloon = unsafe { VZVirtioTraditionalMemoryBalloonDeviceConfiguration::new() };
    let balloon_devices: Retained<NSArray<VZMemoryBalloonDeviceConfiguration>> =
        NSArray::from_slice(&[&balloon as &VZMemoryBalloonDeviceConfiguration]);
    unsafe { config.setMemoryBalloonDevices(&balloon_devices) };

    // VirtioFS multi-directory share (supports live hot-updating on a running VM).
    let tag = NSString::from_str(VIRTIOFS_TAG);
    let fs_dev = unsafe {
        VZVirtioFileSystemDeviceConfiguration::initWithTag(
            VZVirtioFileSystemDeviceConfiguration::alloc(),
            &tag,
        )
    };
    let multi_share = build_multiple_directory_share(&spec.initial_shares)?;
    let share_base: &VZDirectoryShare = &multi_share;
    unsafe { fs_dev.setShare(Some(share_base)) };
    let fs_devices: Retained<NSArray<VZDirectorySharingDeviceConfiguration>> =
        NSArray::from_slice(&[&fs_dev as &VZDirectorySharingDeviceConfiguration]);
    unsafe { config.setDirectorySharingDevices(&fs_devices) };

    // Virtio-vsock device for PTY multiplexing, live mounts, and `navix cp`.
    let sock_dev = unsafe { VZVirtioSocketDeviceConfiguration::new() };
    let sock_devices: Retained<NSArray<VZSocketDeviceConfiguration>> =
        NSArray::from_slice(&[&sock_dev as &VZSocketDeviceConfiguration]);
    unsafe { config.setSocketDevices(&sock_devices) };

    // Serial console log file for boot diagnostics on error.
    if let Some(parent) = spec.boot_log.parent() {
        fs::create_dir_all(parent)?;
    }
    let _ = fs::write(&spec.boot_log, b"");
    let log_url = path_to_nsurl(&spec.boot_log, false);
    if let Ok(serial_attach) = unsafe {
        VZFileSerialPortAttachment::initWithURL_append_error(
            VZFileSerialPortAttachment::alloc(),
            &log_url,
            false,
        )
    } {
        let serial_cfg = unsafe { VZVirtioConsoleDeviceSerialPortConfiguration::new() };
        let attach_base: &VZSerialPortAttachment = &serial_attach;
        unsafe { serial_cfg.setAttachment(Some(attach_base)) };
        let serial_ports: Retained<NSArray<VZSerialPortConfiguration>> =
            NSArray::from_slice(&[&serial_cfg as &VZSerialPortConfiguration]);
        unsafe { config.setSerialPorts(&serial_ports) };
    }

    unsafe { config.validateWithError() }.map_err(|err| {
        anyhow!(
            "VM configuration rejected by Virtualization.framework: {}",
            format_ns_error(&err)
        )
    })?;

    Ok(config)
}

fn build_multiple_directory_share(
    shares: &[(String, PathBuf, bool)],
) -> Result<Retained<VZMultipleDirectoryShare>> {
    let mut keys: Vec<Retained<NSString>> = Vec::with_capacity(shares.len());
    let mut dirs: Vec<Retained<VZSharedDirectory>> = Vec::with_capacity(shares.len());
    for (key, host_path, read_only) in shares {
        if !host_path.is_dir() {
            continue;
        }
        let url = path_to_nsurl(host_path, true);
        let shared = unsafe {
            VZSharedDirectory::initWithURL_readOnly(VZSharedDirectory::alloc(), &url, *read_only)
        };
        keys.push(NSString::from_str(key));
        dirs.push(shared);
    }
    let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
    let dir_refs: Vec<&VZSharedDirectory> = dirs.iter().map(|d| &**d).collect();
    let dict = NSDictionary::from_slices(&key_refs, &dir_refs);
    Ok(unsafe {
        VZMultipleDirectoryShare::initWithDirectories(VZMultipleDirectoryShare::alloc(), &dict)
    })
}

fn load_or_create_machine_id(path: &Path) -> Result<Retained<VZGenericMachineIdentifier>> {
    if let Ok(bytes) = fs::read(path) {
        let data = NSData::with_bytes(&bytes);
        if let Some(id) = unsafe {
            VZGenericMachineIdentifier::initWithDataRepresentation(
                VZGenericMachineIdentifier::alloc(),
                &data,
            )
        } {
            return Ok(id);
        }
    }
    let id = unsafe { VZGenericMachineIdentifier::new() };
    let data = unsafe { id.dataRepresentation() };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, data.to_vec())
        .with_context(|| format!("failed to persist machine ID at {}", path.display()))?;
    Ok(id)
}

fn path_to_nsurl(path: &Path, is_dir: bool) -> Retained<NSURL> {
    let ns_str = NSString::from_str(&path.to_string_lossy());
    NSURL::fileURLWithPath_isDirectory(&ns_str, is_dir)
}

fn format_ns_error(err: &NSError) -> String {
    let desc = err.localizedDescription().to_string();
    let code = err.code();
    let domain = err.domain().to_string();
    if domain == "VZErrorDomain" && code == 1 {
        format!(
            "{desc} (code {code}). Ensure Navix is signed with the com.apple.security.virtualization entitlement."
        )
    } else {
        format!("{desc} ({domain} code {code})")
    }
}
