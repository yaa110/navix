use std::path::PathBuf;

use directories::ProjectDirs;
use navix_macros::ConfigMeta;
use serde::{Deserialize, Serialize};

/// Linux virtual machine settings (macOS only in the settings UI).
#[derive(Deserialize, Clone, Debug, PartialEq, Eq, ConfigMeta)]
#[serde(default)]
pub struct LinuxMachine {
    #[config(
        display_name = "Linux",
        description = "Linux distribution to run in the VM (ubuntu, alpine, or custom)"
    )]
    pub linux: LinuxDistro,
    #[config(
        display_name = "Custom image path",
        description = "Path to a custom native-architecture UEFI Linux disk image (.raw, .img, or .qcow2)",
        placeholder = "/path/to/linux.img"
    )]
    pub custom_image_path: Option<String>,
    #[config(
        display_name = "Storage path",
        description = "Directory where downloaded Ubuntu and Alpine images are stored"
    )]
    pub storage_path: Option<String>,
    #[config(
        display_name = "CPUs",
        description = "Number of virtual CPU cores allocated to the Linux VM",
        min = "1",
        max = "32"
    )]
    pub cpus: u32,
    #[config(
        display_name = "Memory (GB)",
        description = "RAM allocated to the Linux VM in gigabytes",
        min = "1",
        max = "64"
    )]
    pub memory_gb: u32,
    #[config(
        display_name = "Disk size (GB)",
        description = "Virtual disk size in gigabytes for managed Ubuntu and Alpine VMs (sparse)",
        min = "4",
        max = "512"
    )]
    pub disk_gb: u32,
    #[config(
        display_name = "Mounts",
        description = "Host directories mounted into the Linux VM (applied on startup and live)",
        kind = "MountList"
    )]
    pub mounts: Vec<LinuxMount>,
    #[config(
        display_name = "Keep VM running",
        description = "Start the Linux VM automatically on launch and keep it alive when no Linux tabs are open"
    )]
    pub keep_running: bool,
}

/// Built-in or custom Linux image selection.
#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum LinuxDistro {
    #[default]
    Ubuntu,
    Alpine,
    Custom,
}

impl LinuxDistro {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ubuntu => "ubuntu",
            Self::Alpine => "alpine",
            Self::Custom => "custom",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Ubuntu => "Ubuntu Server",
            Self::Alpine => "Alpine Linux",
            Self::Custom => "Custom Linux",
        }
    }
}

/// Host-to-VM directory mount configuration.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct LinuxMount {
    pub host: String,
    pub guest: String,
    pub mode: MountMode,
}

impl Default for LinuxMount {
    fn default() -> Self {
        Self {
            host: String::new(),
            guest: String::new(),
            mode: MountMode::Ro,
        }
    }
}

/// Access mode for a host-to-VM mount.
#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq, Eq, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum MountMode {
    #[default]
    Ro,
    Rw,
}

impl MountMode {
    pub fn is_read_only(self) -> bool {
        matches!(self, Self::Ro)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ro => "ro",
            Self::Rw => "rw",
        }
    }
}

impl Default for LinuxMachine {
    fn default() -> Self {
        Self {
            linux: LinuxDistro::default(),
            custom_image_path: None,
            storage_path: None,
            cpus: default_vm_cpus(),
            memory_gb: 4,
            disk_gb: 20,
            mounts: Vec::new(),
            keep_running: false,
        }
    }
}

impl LinuxMachine {
    /// Returns true if the selected Linux image or its backing storage changed,
    /// requiring the running VM and active Linux tabs to restart.
    pub fn image_changed(&self, other: &Self) -> bool {
        self.linux != other.linux
            || self.resolved_storage_path() != other.resolved_storage_path()
            || (other.linux == LinuxDistro::Custom
                && self.custom_image_path.as_deref().map(str::trim)
                    != other.custom_image_path.as_deref().map(str::trim))
    }
    /// Default storage directory inside the application data folder.
    pub fn default_storage_path() -> PathBuf {
        ProjectDirs::from("", "", "run.navix")
            .map(|dirs| dirs.data_local_dir().join("linux-vm").join("images"))
            .unwrap_or_else(|| PathBuf::from("linux-vm/images"))
    }

    /// Resolved storage directory (configured override or default app folder).
    pub fn resolved_storage_path(&self) -> PathBuf {
        match self
            .storage_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(path) => expand_tilde(path),
            None => Self::default_storage_path(),
        }
    }
}

pub fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    if path == "~"
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home);
    }
    PathBuf::from(path)
}

pub fn default_vm_cpus() -> u32 {
    let host = std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(4);
    (host / 2).clamp(2, 8)
}
