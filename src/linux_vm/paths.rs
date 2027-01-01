use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::manifest::LinuxDistro;

/// Runtime and storage paths for the single Linux VM instance.
#[derive(Clone, Debug)]
pub struct VmPaths {
    pub storage_dir: PathBuf,
    pub runtime_dir: PathBuf,
    pub socket_path: PathBuf,
    pub pid_path: PathBuf,
    pub lock_path: PathBuf,
    pub boot_log_path: PathBuf,
}

impl VmPaths {
    pub fn new(storage_dir: PathBuf) -> Self {
        let runtime_dir = ProjectDirs::from("", "", "run.navix")
            .map(|dirs| dirs.data_local_dir().join("linux-vm").join("run"))
            .unwrap_or_else(|| PathBuf::from("/tmp/navix-linux-vm"));
        Self {
            storage_dir,
            socket_path: runtime_dir.join("control.sock"),
            pid_path: runtime_dir.join("daemon.pid"),
            lock_path: runtime_dir.join("daemon.lock"),
            boot_log_path: runtime_dir.join("serial.log"),
            runtime_dir,
        }
    }

    pub fn metadata_path(&self) -> PathBuf {
        self.storage_dir.join("images.json")
    }

    pub fn distro_disk_path(&self, distro: LinuxDistro, arch: &str) -> PathBuf {
        self.storage_dir
            .join(format!("{}-{}-disk.raw", distro.as_str(), arch))
    }

    pub fn distro_efi_vars_path(&self, key: &str) -> PathBuf {
        self.storage_dir.join(format!("efi-vars-{key}.bin"))
    }

    pub fn distro_machine_id_path(&self, key: &str) -> PathBuf {
        self.storage_dir.join(format!("machine-id-{key}.bin"))
    }

    pub fn cidata_path(&self, key: &str) -> PathBuf {
        self.storage_dir.join(format!("cidata-{key}.img"))
    }

    pub fn custom_qcow2_cache_path(&self, hash_hex: &str) -> PathBuf {
        self.storage_dir.join(format!("custom-{hash_hex}.raw"))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImageRegistry {
    #[serde(default)]
    pub images: BTreeMap<String, DownloadedImage>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DownloadedImage {
    pub distro: String,
    pub version: String,
    pub arch: String,
    pub disk_file: String,
    pub source_url: String,
    pub checksum: String,
}

impl ImageRegistry {
    pub fn key(distro: LinuxDistro, arch: &str) -> String {
        format!("{}:{arch}", distro.as_str())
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

    pub fn downloaded_version(
        &self,
        storage_dir: &Path,
        distro: LinuxDistro,
        arch: &str,
    ) -> Option<String> {
        if matches!(distro, LinuxDistro::Custom) {
            return None;
        }
        let entry = self.images.get(&Self::key(distro, arch))?;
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

pub fn downloaded_version_for(storage_dir: &Path, distro: LinuxDistro) -> Option<String> {
    let registry = ImageRegistry::load(storage_dir);
    registry.downloaded_version(storage_dir, distro, host_arch_slug())
}

/// Deletes downloaded built-in distro images and managed runtime artifacts inside
/// `storage_dir`. Never deletes user-supplied custom image files.
pub fn delete_downloaded_images(storage_dir: &Path) -> Result<usize> {
    if !storage_dir.exists() {
        return Ok(0);
    }
    let mut removed = 0usize;
    let registry = ImageRegistry::load(storage_dir);
    for entry in registry.images.values() {
        let p = storage_dir.join(&entry.disk_file);
        if p.is_file() {
            fs::remove_file(&p).with_context(|| format!("failed to remove {}", p.display()))?;
            removed += 1;
        }
    }

    for entry in fs::read_dir(storage_dir)? {
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let is_managed = name == "images.json"
            || name.starts_with("ubuntu-")
            || name.starts_with("alpine-")
            || name.starts_with("efi-vars-ubuntu")
            || name.starts_with("efi-vars-alpine")
            || name.starts_with("machine-id-ubuntu")
            || name.starts_with("machine-id-alpine")
            || name.starts_with("cidata-ubuntu")
            || name.starts_with("cidata-alpine")
            || name.ends_with(".part");
        if is_managed && entry.path().is_file() {
            fs::remove_file(entry.path())?;
            if name != "images.json" {
                removed += 1;
            }
        }
    }
    Ok(removed)
}
