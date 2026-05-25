#[cfg(target_os = "linux")]
use io_uring::squeue::PushError;
use std::{
    error,
    fmt::{self, Display, Formatter},
    io, result,
};

use crate::PtyId;

pub type Result<T> = result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    #[cfg(target_os = "linux")]
    Push(PushError),
    PtyNotFound(PtyId),
}

impl Error {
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
            Self::PtyNotFound(id) => write!(f, "pty not found: {}", id.0),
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
