use std::{
    error,
    fmt::{self, Display, Formatter},
    io, result,
};

#[cfg(target_os = "linux")]
use io_uring::squeue::PushError;

use crate::PtyId;

/// Result type for PTY operations.
pub type Result<T> = result::Result<T, Error>;

/// Represents errors that occur during PTY operations.
#[derive(Debug)]
pub enum Error {
    /// An I/O error occurred.
    Io(io::Error),
    #[cfg(target_os = "linux")]
    /// Failed to push an entry to the io_uring submission queue.
    Push(PushError),
    /// The specified PTY ID was not found.
    PtyNotFound(PtyId),
}

impl Error {
    /// Creates an error from the last OS error.
    pub fn os_error() -> Self {
        io::Error::last_os_error().into()
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "IO error: {err}"),
            #[cfg(target_os = "linux")]
            Self::Push(err) => write!(f, "push error: {err}"),
            Self::PtyNotFound(PtyId(id)) => write!(f, "pty not found: {id}"),
        }
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

#[cfg(target_os = "linux")]
impl From<PushError> for Error {
    fn from(err: PushError) -> Self {
        Self::Push(err)
    }
}

impl error::Error for Error {}
