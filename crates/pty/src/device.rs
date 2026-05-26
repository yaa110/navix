use crate::{Error, Result};
use std::{
    ffi::{CStr, CString},
    hash::{Hash, Hasher},
    iter,
    os::fd::RawFd,
    path::Path,
    ptr,
};

/// Unique identifier for a managed PTY instance.
#[derive(Debug, Clone, Copy, Hash, Eq, PartialEq)]
pub struct PtyId(pub u64);

pub(crate) type Pid = u32;

#[derive(Debug, Clone)]
pub(crate) struct PtyState {
    pub primary_fd: RawFd,
    pub pid: Pid,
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
        }
    }
}

pub(crate) fn forkpty(
    command: &str,
    args: &[&str],
    env: &[(&str, &str)],
    login: bool,
    cols: u16,
    rows: u16,
) -> Result<PtyState> {
    let primary_fd = openpty()?;
    let buf = ptsname(primary_fd).inspect_err(|_err| {
        unsafe { libc::close(primary_fd) };
    })?;
    let secondary_path = unsafe { CStr::from_ptr(buf.as_ptr()) };

    set_winsize(primary_fd, cols, rows)?;

    match unsafe { libc::fork() } {
        -1 => {
            let err = Error::os_error();
            unsafe { libc::close(primary_fd) };
            Err(err)
        }
        0 => unsafe {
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

            #[cfg(target_os = "macos")]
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

            env.iter().for_each(|(k, v)| {
                let key = CString::new(*k).unwrap_or_default();
                let val = CString::new(*v).unwrap_or_default();
                libc::setenv(key.as_ptr(), val.as_ptr(), 1);
            });

            let shell_name = Path::new(command)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(command);
            let arg0 = if login {
                CString::new(format!("-{}", shell_name))
            } else {
                CString::new(shell_name)
            }
            .unwrap_or_default();
            let argc = iter::once(arg0)
                .chain(args.iter().map(|a| CString::new(*a).unwrap_or_default()))
                .collect::<Vec<_>>();

            let cmd = CString::new(command).unwrap_or_default();
            let mut argv = Vec::with_capacity(argc.len() + 1);
            for s in &argc {
                argv.push(s.as_ptr());
            }
            argv.push(ptr::null());

            libc::execvp(cmd.as_ptr(), argv.as_ptr());
            libc::_exit(libc::EXIT_FAILURE);
        },
        pid => Ok(PtyState {
            primary_fd,
            pid: pid as _,
        }),
    }
}

pub(crate) fn set_winsize(fd: RawFd, cols: u16, rows: u16) -> Result<()> {
    let winsize = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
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
    if flags >= 0 {
        unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    }

    Ok(fd)
}

#[cfg(target_os = "linux")]
fn ptsname(fd: RawFd) -> Result<[libc::c_char; 256]> {
    let mut buf = [0; 256];
    if unsafe { libc::ptsname_r(fd, buf.as_mut_ptr(), buf.len()) } != libc::EXIT_SUCCESS {
        return Err(Error::os_error());
    }
    Ok(buf)
}

#[cfg(target_os = "macos")]
fn ptsname(fd: RawFd) -> Result<[libc::c_char; 256]> {
    let mut buf = [0; 256];
    if unsafe { libc::ioctl(fd, libc::TIOCPTYGNAME as _, buf.as_mut_ptr()) } != libc::EXIT_SUCCESS {
        return Err(Error::os_error());
    }
    Ok(buf)
}
