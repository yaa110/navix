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

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub bytes_per_sec: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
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
    CopyToVm {
        guest_path: String,
    },
    CopyFromVm {
        guest_path: String,
    },
    Shutdown,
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
}

impl DaemonResponse {
    pub fn ok() -> Self {
        Self {
            ok: true,
            error: None,
            status: None,
            mount_errors: Vec::new(),
            is_dir: false,
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(msg.into()),
            status: None,
            mount_errors: Vec::new(),
            is_dir: false,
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
