use std::io;

use crate::{Error, Interest, PtyId};

#[test]
fn test_interest_contains() {
    let read = Interest::READ;
    let write = Interest::WRITE;
    let both = read | write;

    assert!(both.contains(read));
    assert!(both.contains(write));
    assert!(!read.contains(write));
}

#[test]
fn test_error_display() {
    let io_err = Error::Io(io::Error::new(io::ErrorKind::Other, "test"));
    assert!(format!("{}", io_err).contains("test"));

    let pty_err = Error::PtyNotFound(PtyId(123));
    assert!(format!("{}", pty_err).contains("123"));
}
