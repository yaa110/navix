use std::io::{self, Read, Write};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

pub const GUEST_VSOCK_PORT: u32 = 5000;

pub const STREAM_DATA: u8 = 0x01;
pub const STREAM_RESIZE: u8 = 0x02;
pub const STREAM_EXIT: u8 = 0x03;

const MAX_FRAME_LEN: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct VmStatus {
    pub state: VmPhase,
    pub message: String,
    pub progress: Option<DownloadProgress>,
    pub error: Option<String>,
    pub distro: String,
    pub version: Option<String>,
    #[serde(default)]
    pub docker_ready: bool,
    #[serde(default)]
    pub docker_installing: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docker_error: Option<String>,
    #[serde(default)]
    pub boot_seq: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mount_errors: Vec<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum VmPhase {
    Preparing,
    Downloading,
    Verifying,
    Converting,
    Booting,
    Ready,
    Error,
    Stopping,
}

impl VmPhase {
    pub fn is_downloading(self) -> bool {
        matches!(
            self,
            Self::Preparing | Self::Downloading | Self::Verifying | Self::Converting
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub bytes_per_sec: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct MountEntrySpec {
    pub host: String,
    pub guest: String,
    pub read_only: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum DaemonRequest {
    Status,
    Retry,
    AdoptParent {
        pid: u32,
    },
    OpenPty {
        cols: u16,
        rows: u16,
        cwd: Option<String>,
        term: String,
        colorterm: String,
    },
    SyncMounts {
        mounts: Vec<MountEntrySpec>,
    },
    SetupDocker {
        enable: bool,
    },
    CopyToVm {
        guest_path: String,
        #[serde(default)]
        src_name: String,
        #[serde(default)]
        src_is_dir: bool,
        #[serde(default)]
        force: bool,
    },
    CopyFromVm {
        guest_path: String,
        #[serde(default)]
        exclude_dirs: Vec<String>,
        #[serde(default)]
        include_git: bool,
    },
    Shutdown {
        #[serde(default)]
        cleanup_instance: bool,
        #[serde(default)]
        allow_download_finish: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DaemonResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<VmStatus>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mount_errors: Vec<String>,
    #[serde(default)]
    pub is_dir: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src_name: Option<String>,
}

/// Commands sent from Settings TUI to the running main Navix terminal GUI so
/// all VM stop/kill/restart/recreate operations happen in the main terminal.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum GuiControlRequest {
    RestartVm,
    RecreateVm,
    DeleteDownloadedImages { storage_path: Option<String> },
    ReloadConfig,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct GuiControlResponse {
    pub ok: bool,
    pub message: String,
}

impl DaemonResponse {
    pub fn ok() -> Self {
        Self {
            ok: true,
            error: None,
            status: None,
            mount_errors: Vec::new(),
            is_dir: false,
            src_name: None,
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(msg.into()),
            status: None,
            mount_errors: Vec::new(),
            is_dir: false,
            src_name: None,
        }
    }
}

pub fn write_frame<W: Write>(w: &mut W, payload: &[u8]) -> io::Result<()> {
    let len = u32::try_from(payload.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame too large"))?;
    w.write_all(&len.to_be_bytes())?;
    if !payload.is_empty() {
        w.write_all(payload)?;
    }
    w.flush()
}

pub fn read_frame<R: Read>(r: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut hdr = [0u8; 4];
    match r.read_exact(&mut hdr) {
        Ok(()) => {},
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(err) => return Err(err),
    }
    let len = u32::from_be_bytes(hdr) as usize;
    if len > MAX_FRAME_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame length {len} exceeds maximum"),
        ));
    }
    let mut buf = vec![0u8; len];
    if len > 0 {
        r.read_exact(&mut buf)?;
    }
    Ok(Some(buf))
}

pub fn write_json<W: Write, T: Serialize>(w: &mut W, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    write_frame(w, &bytes)?;
    Ok(())
}

pub fn read_json<R: Read, T: for<'de> Deserialize<'de>>(r: &mut R) -> Result<T> {
    let Some(bytes) = read_frame(r)? else {
        bail!("connection closed unexpectedly");
    };
    Ok(serde_json::from_slice(&bytes)?)
}

pub fn encode_resize_frame(cols: u16, rows: u16) -> [u8; 5] {
    let c = cols.to_be_bytes();
    let r = rows.to_be_bytes();
    [STREAM_RESIZE, c[0], c[1], r[0], r[1]]
}
