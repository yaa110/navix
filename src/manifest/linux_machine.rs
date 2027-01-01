use std::path::PathBuf;

use directories::ProjectDirs;
use navix_macros::ConfigMeta;
use serde::{Deserialize, Serialize};

pub const MIN_VM_CPUS: u32 = 1;
pub const DEFAULT_VM_CPUS: u32 = 1;
pub const MIN_VM_MEMORY_MB: u64 = 512;
pub const DEFAULT_VM_MEMORY_MB: u64 = 1024;
pub const MIN_VM_DISK_GB: u32 = 4;
pub const MAX_VM_DISK_GB: u32 = 512;
pub const DEFAULT_VM_DISK_GB: u32 = 20;

/// Linux virtual machine settings (macOS only in the settings UI).
#[derive(Deserialize, Clone, Debug, PartialEq, Eq, ConfigMeta)]
#[serde(default)]
pub struct LinuxMachine {
    #[config(
        display_name = "Linux",
        description = "Built-in Linux distribution (Ubuntu Server LTS)"
    )]
    pub linux: LinuxDistro,
    #[config(
        display_name = "Image download URL",
        description = "Optional direct URL for downloading the Ubuntu Server image (empty uses official Ubuntu LTS releases; only affects new downloads)",
        placeholder = "https://cloud-images.ubuntu.com/..."
    )]
    pub download_url: Option<String>,
    #[config(
        display_name = "Storage path",
        description = "Directory where downloaded Ubuntu images and VM state are stored"
    )]
    pub storage_path: Option<String>,
    #[config(
        display_name = "CPUs",
        description = "Virtual CPU cores allocated to the Linux VM (1 up to host core count; takes effect after restarting the VM)",
        min = "1",
        max = "256"
    )]
    pub cpus: u32,
    #[config(
        display_name = "Memory (MiB)",
        description = "RAM allocated to the Linux VM in MiB (512 MiB up to host RAM; takes effect after restarting the VM)",
        min = "512",
        max = "1048576"
    )]
    pub memory_mb: u64,
    #[config(
        display_name = "Disk size (GB)",
        description = "Virtual disk size in gigabytes for the Ubuntu Server VM (sparse, 4–512 GB; growing takes effect after restarting the VM)",
        min = "4",
        max = "512"
    )]
    pub disk_gb: u32,
    #[config(
        display_name = "Mounts",
        description = "Host folders mounted into the Linux VM (applied by Navix when config is saved)",
        kind = "MountList"
    )]
    pub mounts: Vec<LinuxMount>,
    #[config(
        display_name = "Persist VM",
        description = "Preserve VM disk and state across restarts (when disabled, VM files are cleaned up on stop and a fresh VM is created each time)"
    )]
    pub persist_vm: bool,
    #[config(
        display_name = "Docker (always-on VM)",
        description = "Keep the Linux VM running while Navix is open and run Docker Engine inside it (closing Navix still stops the VM). Connect from macOS using DOCKER_HOST."
    )]
    pub docker: bool,
}

/// Supported built-in Linux distribution.
#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum LinuxDistro {
    #[default]
    Ubuntu,
}

impl LinuxDistro {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ubuntu => "ubuntu",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Ubuntu => "Ubuntu Server",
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
            download_url: None,
            storage_path: None,
            cpus: DEFAULT_VM_CPUS,
            memory_mb: DEFAULT_VM_MEMORY_MB,
            disk_gb: DEFAULT_VM_DISK_GB,
            mounts: Vec::new(),
            persist_vm: true,
            docker: false,
        }
    }
}

impl LinuxMachine {
    /// Default storage directory inside the application data folder.
    pub fn default_storage_path() -> PathBuf {
        ProjectDirs::from("", "", "run.navix")
            .map(|dirs| dirs.data_local_dir().join("linux-vm").join("images"))
            .unwrap_or_else(|| PathBuf::from("linux-vm/images"))
    }

    /// Host Unix socket path bridged to Docker Engine inside the Linux VM.
    pub fn docker_socket_path() -> PathBuf {
        expand_tilde("~/.navix/docker.sock")
    }

    /// Shell guide shown in Settings TUI when `docker` is enabled.
    pub fn docker_host_guide() -> &'static str {
        "Guide: add `export DOCKER_HOST=\"unix://$HOME/.navix/docker.sock\"` to your macOS shell profile."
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

    /// Returns the trimmed custom download URL override, if set.
    pub fn custom_download_url(&self) -> Option<&str> {
        self.download_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// CPU count clamped strictly to `[MIN_VM_CPUS, host_max_cpus()]`.
    pub fn clamped_cpus(&self) -> u32 {
        self.cpus.clamp(MIN_VM_CPUS, host_max_cpus())
    }

    /// Memory in MiB clamped strictly to `[MIN_VM_MEMORY_MB, host_max_memory_mb()]`.
    pub fn clamped_memory_mb(&self) -> u64 {
        self.memory_mb.clamp(MIN_VM_MEMORY_MB, host_max_memory_mb())
    }

    /// Disk size in GB clamped strictly to `[MIN_VM_DISK_GB, MAX_VM_DISK_GB]`.
    pub fn clamped_disk_gb(&self) -> u32 {
        self.disk_gb.clamp(MIN_VM_DISK_GB, MAX_VM_DISK_GB)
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

/// Maximum CPU cores available on the host machine (always >= 1).
pub fn host_max_cpus() -> u32 {
    std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(1)
        .max(MIN_VM_CPUS)
}

/// Maximum physical RAM available on the host machine in MiB (always >= 1024).
pub fn host_max_memory_mb() -> u64 {
    #[cfg(target_os = "macos")]
    {
        let mut bytes: u64 = 0;
        let mut len = std::mem::size_of::<u64>();
        let name = c"hw.memsize";
        let rc = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                (&raw mut bytes).cast(),
                &raw mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc == 0 && bytes > 0 {
            return (bytes / (1024 * 1024)).max(DEFAULT_VM_MEMORY_MB);
        }
    }

    #[cfg(target_os = "linux")]
    {
        if let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") {
            for line in meminfo.lines() {
                if let Some(rest) = line.strip_prefix("MemTotal:") {
                    if let Some(kb) = rest
                        .split_whitespace()
                        .next()
                        .and_then(|v| v.parse::<u64>().ok())
                    {
                        return (kb / 1024).max(DEFAULT_VM_MEMORY_MB);
                    }
                }
            }
        }
    }

    8192
}
