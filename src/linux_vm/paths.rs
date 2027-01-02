use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
#[cfg(target_os = "macos")]
use std::{
    fs::File,
    io::{self, Read},
    os::unix::fs::{MetadataExt, PermissionsExt},
};

#[cfg(target_os = "macos")]
use anyhow::bail;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
#[cfg(target_os = "macos")]
use sha2::{Digest, Sha256};

use crate::manifest::LinuxMachine;

/// Runtime and storage paths for the single Linux VM instance.
#[derive(Clone, Debug)]
pub struct VmPaths {
    pub storage_dir: PathBuf,
    pub runtime_dir: PathBuf,
    pub socket_path: PathBuf,
    pub gui_control_socket_path: PathBuf,
    pub pid_path: PathBuf,
    pub lock_path: PathBuf,
    pub spawn_lock_path: PathBuf,
    pub active_slot_path: PathBuf,
    pub boot_log_path: PathBuf,
    pub docker_socket_path: PathBuf,
    slot: Option<u32>,
}

impl VmPaths {
    pub fn new(storage_dir: PathBuf) -> Self {
        let runtime_dir = default_runtime_dir();
        Self {
            storage_dir,
            socket_path: runtime_dir.join("control.sock"),
            gui_control_socket_path: runtime_dir.join("gui-control.sock"),
            pid_path: runtime_dir.join("daemon.pid"),
            lock_path: runtime_dir.join("daemon.lock"),
            spawn_lock_path: runtime_dir.join("spawn.lock"),
            active_slot_path: runtime_dir.join("active-slot"),
            boot_log_path: runtime_dir.join("serial.log"),
            docker_socket_path: LinuxMachine::docker_socket_path(),
            runtime_dir,
            slot: None,
        }
    }

    /// Returns a copy with an alternate control socket/pid/lock slot, used when
    /// a leaked daemon cannot be killed and a fresh VM must still start.
    pub fn with_fallback_slot(&self, tag: u32) -> Self {
        let mut next = self.clone();
        next.socket_path = self.runtime_dir.join(format!("control-{tag}.sock"));
        next.pid_path = self.runtime_dir.join(format!("daemon-{tag}.pid"));
        next.lock_path = self.runtime_dir.join(format!("daemon-{tag}.lock"));
        next.boot_log_path = self.runtime_dir.join(format!("serial-{tag}.log"));
        next.slot = Some(tag);
        next
    }

    pub fn base_image_path(&self, arch: &str) -> PathBuf {
        self.storage_dir.join(format!("ubuntu-base-{arch}.raw"))
    }

    pub fn base_checksum_path(&self, arch: &str) -> PathBuf {
        self.storage_dir
            .join(format!("ubuntu-base-{arch}.raw.sha256"))
    }

    pub fn download_part_path(&self, arch: &str) -> PathBuf {
        let prefix = match self.slot {
            Some(tag) => format!("ubuntu-download-{tag}-{arch}"),
            None => format!("ubuntu-download-{arch}"),
        };
        self.storage_dir.join(format!("{prefix}.part"))
    }

    pub fn download_part_meta_path(&self, arch: &str) -> PathBuf {
        let prefix = match self.slot {
            Some(tag) => format!("ubuntu-download-{tag}-{arch}"),
            None => format!("ubuntu-download-{arch}"),
        };
        self.storage_dir.join(format!("{prefix}.part.meta"))
    }

    pub fn instance_dir(&self) -> PathBuf {
        match self.slot {
            Some(tag) => self.storage_dir.join(format!("instance-slot-{tag}")),
            None => self.storage_dir.join("instance"),
        }
    }

    pub fn cleanup_instance(&self) -> Result<()> {
        cleanup_instance_dir(&self.instance_dir())
    }

    pub fn instance_disk_path(&self) -> PathBuf {
        self.instance_dir().join("disk.raw")
    }

    pub fn instance_efi_vars_path(&self) -> PathBuf {
        self.instance_dir().join("efi-vars.bin")
    }

    pub fn instance_machine_id_path(&self) -> PathBuf {
        self.instance_dir().join("machine-id.bin")
    }

    pub fn instance_cidata_path(&self) -> PathBuf {
        self.instance_dir().join("cidata.img")
    }
}

pub fn default_runtime_dir() -> PathBuf {
    // Keep Unix socket paths short (< 103-byte macOS sun_path limit regardless
    // of username length) and user-scoped by effective UID.
    let uid = unsafe { libc::geteuid() };
    PathBuf::from(format!("/tmp/navix-vm-{uid}"))
}

/// Ensures `dir` exists as a real (non-symlink) directory owned by the current
/// user with `0o700` permissions.
#[cfg(target_os = "macos")]
pub fn ensure_private_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir)
        .with_context(|| format!("failed to create directory {}", dir.display()))?;
    let meta = fs::symlink_metadata(dir)
        .with_context(|| format!("failed to stat directory {}", dir.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        bail!(
            "runtime directory {} must be a real directory, not a symlink",
            dir.display()
        );
    }
    let expected_uid = unsafe { libc::geteuid() };
    if meta.uid() != expected_uid {
        bail!(
            "runtime directory {} is owned by uid {}, expected {}",
            dir.display(),
            meta.uid(),
            expected_uid
        );
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
        .with_context(|| format!("failed to set 0700 permissions on {}", dir.display()))?;
    Ok(())
}

/// Restricts a bound Unix domain socket to owner read/write (`0o600`).
#[cfg(target_os = "macos")]
pub fn restrict_socket_permissions(path: &Path) {
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImageRegistry {
    #[serde(default)]
    pub images: BTreeMap<String, DownloadedImage>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DownloadedImage {
    pub version: String,
    pub arch: String,
    pub disk_file: String,
    pub source_url: String,
    pub base_sha256: String,
}

impl ImageRegistry {
    pub fn key(arch: &str) -> String {
        format!("ubuntu:{arch}")
    }

    pub fn load(storage_dir: &Path) -> Self {
        let path = storage_dir.join("images.json");
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self, storage_dir: &Path) -> Result<()> {
        fs::create_dir_all(storage_dir)?;
        let path = storage_dir.join("images.json");
        let tmp = storage_dir.join(format!("images.json.tmp.{}", std::process::id()));
        let bytes = serde_json::to_vec_pretty(self)?;
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn downloaded_version(&self, storage_dir: &Path, arch: &str) -> Option<String> {
        let entry = self.images.get(&Self::key(arch))?;
        let disk = storage_dir.join(&entry.disk_file);
        disk.is_file().then(|| entry.version.clone())
    }
}

pub fn host_arch_slug() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "amd64"
    }
}

pub fn downloaded_ubuntu_version(storage_dir: &Path) -> Option<String> {
    let registry = ImageRegistry::load(storage_dir);
    registry.downloaded_version(storage_dir, host_arch_slug())
}

/// Removes only the mutable VM instance state (`instance/`), keeping the
/// verified base image intact for instant fresh cloning.
pub fn cleanup_instance_state(storage_dir: &Path) -> Result<()> {
    cleanup_instance_dir(&storage_dir.join("instance"))
}

fn cleanup_instance_dir(dir: &Path) -> Result<()> {
    if dir.exists() {
        fs::remove_dir_all(dir)
            .with_context(|| format!("failed to remove VM instance dir {}", dir.display()))?;
    }
    Ok(())
}

/// Removes all downloaded Ubuntu base images, checksums, partial downloads,
/// registry metadata, and VM instance state inside `storage_dir`.
pub fn delete_all_images_and_state(storage_dir: &Path) -> Result<usize> {
    if !storage_dir.exists() {
        return Ok(0);
    }
    let mut removed = 0usize;
    for entry in fs::read_dir(storage_dir)? {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if path.is_dir() && (name == "instance" || name.starts_with("instance-slot-")) {
            fs::remove_dir_all(&path)?;
            removed += 1;
        }
    }

    for entry in fs::read_dir(storage_dir)? {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let is_managed = name == "images.json"
            || name.starts_with("images.json.tmp.")
            || (name.starts_with("ubuntu-base-")
                && (name.ends_with(".raw")
                    || name.ends_with(".raw.sha256")
                    || name.ends_with(".raw.tmp")))
            || (name.starts_with("ubuntu-download-")
                && (name.ends_with(".part") || name.ends_with(".part.meta")))
            || (name.starts_with("ubuntu-") && name.ends_with(".img"));
        if is_managed {
            fs::remove_file(&path)?;
            if name != "images.json" && !name.starts_with("images.json.tmp.") {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

/// Clones `base_path` to `instance_disk_path` using APFS copy-on-write
/// `clonefile(2)` on macOS, falling back to `fs::copy` on non-APFS volumes.
pub fn clone_base_to_instance(base_path: &Path, instance_disk_path: &Path) -> Result<()> {
    if let Some(parent) = instance_disk_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let _ = fs::remove_file(instance_disk_path);

    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;
        if let (Ok(c_src), Ok(c_dst)) = (
            CString::new(base_path.to_string_lossy().as_bytes()),
            CString::new(instance_disk_path.to_string_lossy().as_bytes()),
        ) {
            unsafe extern "C" {
                fn clonefile(
                    src: *const libc::c_char,
                    dst: *const libc::c_char,
                    flags: u32,
                ) -> libc::c_int;
            }
            if unsafe { clonefile(c_src.as_ptr(), c_dst.as_ptr(), 0) } == 0 {
                return Ok(());
            }
        }
    }

    fs::copy(base_path, instance_disk_path).with_context(|| {
        format!(
            "failed to clone base image {} to {}",
            base_path.display(),
            instance_disk_path.display()
        )
    })?;
    Ok(())
}

/// Computes the lowercase hex SHA-256 digest of a file on disk.
#[cfg(target_os = "macos")]
pub fn compute_file_sha256(path: &Path) -> io::Result<String> {
    compute_file_sha256_cancellable(path, || false)
}

/// Computes the lowercase hex SHA-256 digest of a file on disk, aborting with
/// `ErrorKind::Interrupted` when `should_cancel()` returns `true`.
#[cfg(target_os = "macos")]
pub fn compute_file_sha256_cancellable<C>(path: &Path, should_cancel: C) -> io::Result<String>
where
    C: Fn() -> bool,
{
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if should_cancel() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "checksum verification cancelled",
            ));
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

/// Verifies the stored base image against its `.sha256` sidecar (and registry).
/// Returns `Ok(Some(version))` when intact, or `Ok(None)` after removing any
/// corrupt/missing image and checksum files.
#[cfg(target_os = "macos")]
pub fn verify_or_purge_base_image(paths: &VmPaths, arch: &str) -> Result<Option<String>> {
    let base = paths.base_image_path(arch);
    let checksum_file = paths.base_checksum_path(arch);
    let mut registry = ImageRegistry::load(&paths.storage_dir);
    let key = ImageRegistry::key(arch);

    if !base.is_file() {
        let _ = fs::remove_file(&checksum_file);
        if registry.images.remove(&key).is_some() {
            let _ = registry.save(&paths.storage_dir);
        }
        return Ok(None);
    }

    let expected = fs::read_to_string(&checksum_file)
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s.len() == 64)
        .or_else(|| {
            registry
                .images
                .get(&key)
                .map(|e| e.base_sha256.trim().to_ascii_lowercase())
                .filter(|s| s.len() == 64)
        });

    let Some(expected) = expected else {
        purge_base_image(
            &base,
            &checksum_file,
            &mut registry,
            &key,
            &paths.storage_dir,
        );
        return Ok(None);
    };

    let actual = compute_file_sha256(&base)?;
    if actual != expected {
        purge_base_image(
            &base,
            &checksum_file,
            &mut registry,
            &key,
            &paths.storage_dir,
        );
        return Ok(None);
    }

    // Ensure sidecar exists if we verified from registry.
    if !checksum_file.is_file() {
        let _ = fs::write(&checksum_file, format!("{expected}\n"));
    }

    let version = registry
        .images
        .get(&key)
        .map(|e| e.version.clone())
        .unwrap_or_else(|| "LTS".to_owned());
    Ok(Some(version))
}

#[cfg(target_os = "macos")]
fn purge_base_image(
    base: &Path,
    checksum_file: &Path,
    registry: &mut ImageRegistry,
    key: &str,
    storage_dir: &Path,
) {
    let _ = fs::remove_file(base);
    let _ = fs::remove_file(checksum_file);
    if registry.images.remove(key).is_some() {
        let _ = registry.save(storage_dir);
    }
}

#[cfg(target_os = "macos")]
pub fn hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
    }
    s
}
