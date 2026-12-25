use std::{
    ffi::{CStr, CString},
    hash::{Hash, Hasher},
    os::fd::RawFd,
    path::Path,
    ptr,
};

use crate::{Error, Result};

/// Unique identifier for a managed PTY device.
#[derive(Debug, Clone, Copy, Hash, Eq, PartialEq)]
pub struct PtyId(pub u64);

pub type Pid = u32;

#[derive(Debug, Clone)]
pub struct PtyState {
    pub primary_fd: RawFd,
    pub pid: Pid,
    /// Path to the secondary PTY device (macOS only).
    /// Stored as CString to avoid re-querying via ptsname on each resize.
    /// On macOS, TIOCSWINSZ must be called on the secondary PTY, not the primary.
    #[cfg(target_os = "macos")]
    pub(crate) secondary_path: std::ffi::CString,
}

impl PartialEq for PtyState {
    fn eq(&self, other: &Self) -> bool {
        self.pid == other.pid
    }
}

impl Eq for PtyState {}

impl Hash for PtyState {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.pid.hash(state);
    }
}

impl From<libc::pid_t> for PtyState {
    fn from(pid: libc::pid_t) -> Self {
        Self {
            primary_fd: 0,
            pid: pid as _,
            #[cfg(target_os = "macos")]
            secondary_path: std::ffi::CString::new("").unwrap(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn forkpty(
    command: &str,
    args: &[&str],
    env: &[(&str, &str)],
    login: bool,
    cols: u16,
    rows: u16,
    xpixel: u16,
    ypixel: u16,
    cwd: Option<&str>,
) -> Result<PtyState> {
    fn nul_err(field: &str) -> Error {
        Error::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{field} contains an interior NUL byte"),
        ))
    }

    // Resolve the executable path before forking so we can report errors cleanly.
    let resolved = if command.contains('/') {
        command.to_string()
    } else {
        std::env::var("PATH")
            .unwrap_or_default()
            .split(':')
            .filter_map(|dir| {
                let candidate = format!("{}/{}", dir, command);
                if std::path::Path::new(&candidate).is_file() {
                    Some(candidate)
                } else {
                    None
                }
            })
            .next()
            .unwrap_or_else(|| command.to_string())
    };

    let shell_name = Path::new(command)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(command);
    let arg0 = if login {
        CString::new(format!("-{}", shell_name))
    } else {
        CString::new(shell_name)
    }
    .map_err(|_| nul_err("shell name"))?;

    let mut argc = vec![arg0];
    for a in args {
        argc.push(CString::new(*a).map_err(|_| nul_err("argument"))?);
    }

    let mut envc = Vec::with_capacity(env.len());
    for (k, v) in env {
        if k.contains('\0') || v.contains('\0') {
            return Err(nul_err("environment variable"));
        }
        envc.push(
            CString::new(format!("{}={}", k, v)).map_err(|_| nul_err("environment variable"))?,
        );
    }

    let mut argv: Vec<*const libc::c_char> = Vec::with_capacity(argc.len() + 1);
    for s in &argc {
        argv.push(s.as_ptr());
    }
    argv.push(ptr::null());

    let mut envp: Vec<*const libc::c_char> = Vec::with_capacity(envc.len() + 1);
    for s in &envc {
        envp.push(s.as_ptr());
    }
    envp.push(ptr::null());

    let cmd = CString::new(resolved).map_err(|_| nul_err("command path"))?;
    let cwd_cstr = match cwd {
        Some(dir) if !dir.is_empty() => Some(CString::new(dir).map_err(|_| nul_err("cwd"))?),
        _ => None,
    };
    let primary_fd = openpty()?;
    let buf = ptsname(primary_fd).inspect_err(|_err| {
        unsafe { libc::close(primary_fd) };
    })?;
    let path_len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    // `libc::c_char` is `i8` on macOS but `u8` on Linux: the cast is a
    // no-op there, so silence the platform-dependent lint instead of branching.
    #[allow(clippy::unnecessary_cast)]
    let path_bytes: Vec<u8> = buf[..path_len].iter().map(|&c| c as u8).collect();
    let secondary_path_cstr = std::ffi::CString::new(path_bytes).map_err(|_| {
        unsafe { libc::close(primary_fd) };
        std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid secondary path")
    })?;
    let secondary_path = unsafe { CStr::from_ptr(secondary_path_cstr.as_ptr()) };

    match unsafe { libc::fork() } {
        -1 => {
            let err = Error::os_error();
            unsafe { libc::close(primary_fd) };
            Err(err)
        },
        0 => unsafe {
            // Detach from the parent's controlling terminal and become
            // session leader so the secondary can be assigned as the new
            // controlling terminal below.
            libc::setsid();

            let secondary;
            loop {
                let res = libc::open(secondary_path.as_ptr(), libc::O_RDWR | libc::O_NOCTTY);
                if res >= 0 {
                    secondary = res;
                    break;
                }
                if std::io::Error::last_os_error().raw_os_error().unwrap_or(0) != libc::EINTR {
                    // Always use _exit for the child process to avoid double flush.
                    libc::_exit(libc::EXIT_FAILURE);
                }
            }

            let winsize = libc::winsize {
                ws_row: rows,
                ws_col: cols,
                ws_xpixel: xpixel,
                ws_ypixel: ypixel,
            };
            libc::ioctl(secondary, libc::TIOCSWINSZ, &winsize);

            // IUTF8 tells the kernel line discipline that this terminal
            // handles UTF-8, so backspace correctly erases multi-byte
            // characters (CJK, emoji, etc.) rather than single bytes.
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            {
                let mut termios: libc::termios = std::mem::zeroed();
                if libc::tcgetattr(secondary, &mut termios) == 0 {
                    termios.c_iflag |= libc::IUTF8;
                    libc::tcsetattr(secondary, libc::TCSANOW, &termios);
                }
            }

            // Reset signals that the Rust runtime or parent process may have
            // ignored (notably SIGPIPE) so child shells and pipelines behave
            // normally.
            for sig in [
                libc::SIGPIPE,
                libc::SIGINT,
                libc::SIGQUIT,
                libc::SIGTSTP,
                libc::SIGTTIN,
                libc::SIGTTOU,
                libc::SIGCHLD,
            ] {
                libc::signal(sig, libc::SIG_DFL);
            }

            #[cfg(any(target_os = "macos", target_os = "linux"))]
            {
                if libc::ioctl(secondary, libc::TIOCSCTTY as _, 0) != 0 {
                    libc::_exit(1);
                }
            }

            libc::dup2(secondary, libc::STDIN_FILENO);
            libc::dup2(secondary, libc::STDOUT_FILENO);
            libc::dup2(secondary, libc::STDERR_FILENO);
            if secondary > 2 {
                libc::close(secondary);
            }

            // Change to the requested working directory before exec (prepared
            // before fork so no heap allocation happens in the child).
            if let Some(ref dir) = cwd_cstr {
                libc::chdir(dir.as_ptr());
            }

            // argv and envp were prepared before fork; no heap allocation here.
            libc::execve(cmd.as_ptr(), argv.as_ptr(), envp.as_ptr());
            libc::_exit(libc::EXIT_FAILURE);
        },
        pid => Ok(PtyState {
            primary_fd,
            pid: pid as _,
            #[cfg(target_os = "macos")]
            secondary_path: secondary_path_cstr,
        }),
    }
}

pub(crate) fn set_winsize(fd: RawFd, cols: u16, rows: u16, xpixel: u16, ypixel: u16) -> Result<()> {
    let winsize = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: xpixel,
        ws_ypixel: ypixel,
    };
    if unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, &winsize) } != libc::EXIT_SUCCESS {
        Err(Error::os_error())
    } else {
        Ok(())
    }
}

fn openpty() -> Result<RawFd> {
    let fd = unsafe { libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(Error::os_error());
    }

    if unsafe { libc::grantpt(fd) } != libc::EXIT_SUCCESS {
        let err = Error::os_error();
        unsafe { libc::close(fd) };
        return Err(err);
    }

    if unsafe { libc::unlockpt(fd) } != libc::EXIT_SUCCESS {
        let err = Error::os_error();
        unsafe { libc::close(fd) };
        return Err(err);
    }

    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL, 0) };
    if flags >= 0 && unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        let err = Error::os_error();
        unsafe { libc::close(fd) };
        return Err(err);
    }

    Ok(fd)
}

#[cfg(target_os = "linux")]
pub(crate) fn ptsname(fd: RawFd) -> Result<[libc::c_char; 256]> {
    let mut buf = [0; 256];
    if unsafe { libc::ptsname_r(fd, buf.as_mut_ptr(), buf.len()) } != libc::EXIT_SUCCESS {
        return Err(Error::os_error());
    }
    Ok(buf)
}

#[cfg(target_os = "macos")]
pub(crate) fn ptsname(fd: RawFd) -> Result<[libc::c_char; 256]> {
    let mut buf = [0; 256];
    if unsafe { libc::ioctl(fd, libc::TIOCPTYGNAME as _, buf.as_mut_ptr()) } != libc::EXIT_SUCCESS {
        return Err(Error::os_error());
    }
    Ok(buf)
}
