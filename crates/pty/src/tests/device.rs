use crate::{
    Error,
    device::{forkpty, set_winsize},
};

fn is_pty_available() -> bool {
    match forkpty("true", &[], &[], false, 80, 24) {
        Ok(state) => {
            unsafe { libc::close(state.primary_fd) };
            true
        },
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

    #[cfg(target_os = "macos")]
    {
        let secondary =
            unsafe { libc::open(state.secondary_path.as_ptr(), libc::O_RDWR | libc::O_NOCTTY) };
        assert!(secondary >= 0, "Failed to open secondary PTY");
        let resize_result = set_winsize(secondary, 100, 40);
        assert!(resize_result.is_ok());
        unsafe { libc::close(secondary) };
    }

    #[cfg(not(target_os = "macos"))]
    {
        let resize_result = set_winsize(state.primary_fd, 100, 40);
        assert!(resize_result.is_ok());
    }

    unsafe { libc::close(state.primary_fd) };
}

#[test]
fn test_forkpty_child_exit_status() {
    if !is_pty_available() {
        return;
    }
    // Test with true (should exit 0)
    let state = forkpty("true", &[], &[], false, 80, 24).unwrap();
    let mut status = 0i32;
    unsafe { libc::waitpid(state.pid as i32, &mut status, 0) };
    assert_eq!(libc::WEXITSTATUS(status), 0, "true should exit 0");

    // Test with echo (should exit 0)
    let state2 = forkpty("echo", &["hello"], &[], false, 80, 24).unwrap();
    let mut status2 = 0i32;
    unsafe { libc::waitpid(state2.pid as i32, &mut status2, 0) };
    let exit_code = libc::WEXITSTATUS(status2);
    assert_eq!(exit_code, 0, "echo hello should exit 0, got {}", exit_code);

    unsafe { libc::close(state.primary_fd) };
    unsafe { libc::close(state2.primary_fd) };
}
