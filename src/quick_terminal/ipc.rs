#[cfg(target_os = "linux")]
use std::mem;
use std::{
    fs,
    io::{self, BufRead as _, BufReader, Read as _, Seek as _, SeekFrom, Write as _},
    os::unix::{
        fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _},
        io::AsRawFd as _,
        net::{UnixListener, UnixStream},
    },
    path::Path,
    process, str,
    time::Duration,
};

#[cfg(target_os = "linux")]
use libc::SO_PEERCRED;
#[cfg(target_os = "linux")]
use libc::SOL_SOCKET;
#[cfg(target_os = "linux")]
use libc::socklen_t;
#[cfg(target_os = "linux")]
use libc::ucred;
use libc::{EWOULDBLOCK, LOCK_EX, LOCK_NB, LOCK_UN};
use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 2;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum IpcRequest {
    Ping,
    EnsureRunning,
    ReloadConfig,
    Show,
    Hide,
    Toggle,
    ShutdownAndClean,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcResponse {
    pub ok: bool,
    pub version: u32,
    pub pid: u32,
    pub visible: bool,
    pub error: Option<String>,
    /// Identity of the helper executable captured when the helper started.
    /// Missing in responses from older helpers, which must be restarted.
    #[serde(default)]
    pub helper_build_id: Option<String>,
}

impl IpcResponse {
    pub fn ok(visible: bool) -> Self {
        Self {
            ok: true,
            version: PROTOCOL_VERSION,
            pid: process::id(),
            visible,
            error: None,
            helper_build_id: None,
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            version: PROTOCOL_VERSION,
            pid: process::id(),
            visible: false,
            error: Some(message.into()),
            helper_build_id: None,
        }
    }
}

/// Captures filesystem metadata identifying the executable loaded by a helper.
pub(crate) fn executable_build_id(path: &Path) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    Some(format!(
        "{}:{}:{}:{}:{}:{}:{}",
        metadata.dev(),
        metadata.ino(),
        metadata.len(),
        metadata.mtime(),
        metadata.mtime_nsec(),
        metadata.ctime(),
        metadata.ctime_nsec(),
    ))
}

/// Acquires the exclusive helper lock for the lifetime of the returned guard.
///
/// Returns `Ok(None)` when another helper already owns the lock. The lock file
/// records the owning PID and is created with `0600` permissions.
pub struct SingleInstanceGuard {
    file: fs::File,
}

impl SingleInstanceGuard {
    pub fn acquire(path: &Path) -> io::Result<Option<Self>> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)?;
        let result = unsafe { libc::flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
        if result == -1 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(EWOULDBLOCK) {
                return Ok(None);
            }
            return Err(err);
        }
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        file.set_len(0)?;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(process::id().to_string().as_bytes())?;
        file.sync_data()?;
        Ok(Some(Self { file }))
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            libc::flock(self.file.as_raw_fd(), LOCK_UN);
        }
    }
}

pub fn read_lock_pid(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Cleans any stale socket path, binds a new listener, and restricts it to
/// owner-only access (`0600`).
pub fn bind_socket(path: &Path) -> io::Result<UnixListener> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    match fs::remove_file(path) {
        Ok(()) => {},
        Err(err) if err.kind() == io::ErrorKind::NotFound => {},
        Err(err) => return Err(err),
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Returns the peer's effective UID for Unix-domain socket authentication.
pub fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    #[cfg(target_os = "macos")]
    {
        let mut uid = 0;
        let mut gid = 0;
        let result = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(uid)
    }
    #[cfg(target_os = "linux")]
    {
        let mut credentials: ucred = unsafe { mem::zeroed() };
        let mut len = mem::size_of::<ucred>() as socklen_t;
        let result = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                SOL_SOCKET,
                SO_PEERCRED,
                (&mut credentials as *mut ucred).cast(),
                &mut len,
            )
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(credentials.uid)
    }
}

pub fn read_request(stream: &mut UnixStream) -> io::Result<IpcRequest> {
    const MAX_REQUEST_BYTES: usize = 64 * 1024;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut bytes = Vec::new();
    let read = reader
        .by_ref()
        .take(MAX_REQUEST_BYTES as u64 + 1)
        .read_until(b'\n', &mut bytes)?;
    if read == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "client closed before sending request",
        ));
    }
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "IPC request is too large",
        ));
    }
    let line = str::from_utf8(&bytes)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))?
        .trim();
    serde_json::from_str(line)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))
}

pub fn write_response(stream: &mut UnixStream, response: &IpcResponse) -> io::Result<()> {
    let mut bytes =
        serde_json::to_vec(response).map_err(|err| io::Error::other(err.to_string()))?;
    bytes.push(b'\n');
    stream.write_all(&bytes)?;
    stream.flush()
}

pub fn send_request(
    path: &Path,
    request: &IpcRequest,
    timeout: Duration,
) -> io::Result<IpcResponse> {
    let stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let mut writer = stream.try_clone()?;
    let mut payload =
        serde_json::to_vec(request).map_err(|err| io::Error::other(err.to_string()))?;
    payload.push(b'\n');
    writer.write_all(&payload)?;
    writer.flush()?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let read = reader.read_line(&mut line)?;
    if read == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "helper closed the IPC connection without a response",
        ));
    }
    let mut line = line.trim();
    if line.len() > 256 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "IPC response is too large",
        ));
    }
    if line.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "empty IPC response",
        ));
    }
    // Trim only after the line read; keep borrow lifetimes simple.
    let owned = line.to_owned();
    line = owned.trim();
    serde_json::from_str(line)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))
}
