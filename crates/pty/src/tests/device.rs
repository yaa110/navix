use crate::Error;
use crate::device::{forkpty, set_winsize};

fn is_pty_available() -> bool {
    match forkpty("true", &[], &[], false, 80, 24) {
        Ok(state) => {
            unsafe { libc::close(state.primary_fd) };
            true
        }
        Err(Error::Io(e)) if e.raw_os_error() == Some(25) => false,
        Err(_) => false,
    }
}

#[test]
fn test_forkpty_basic() {
    if !is_pty_available() {
        return;
    }
    let result = forkpty("echo", &["hello"], &[], false, 80, 24);
    assert!(result.is_ok());
    let state = result.unwrap();
    assert!(state.primary_fd > 0);
    assert!(state.pid > 0);

    unsafe { libc::close(state.primary_fd) };
}

#[test]
fn test_set_winsize() {
    if !is_pty_available() {
        return;
    }
    let result = forkpty("sh", &[], &[], false, 80, 24);
    let state = result.unwrap();

    let resize_result = set_winsize(state.primary_fd, 100, 40);
    assert!(resize_result.is_ok());

    unsafe { libc::close(state.primary_fd) };
}
