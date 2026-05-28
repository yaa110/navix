//! Pseudoterminal (PTY) management and asynchronous I/O.
//!
//! This crate provides a high-performance, asynchronous interface for creating and
//! managing pseudoterminals. It abstracts over OS-specific terminal APIs and event
//! loops, providing a unified interface for terminal emulators.
//!
//! # Architecture
//!
//! The core of the crate is the `EventLoop`, which manages PTY devices and handles
//! asynchronous I/O operations. It leverages different drivers depending on the platform:
//!
//! - **Linux**: Uses a completion-based model backed by `io_uring` for high-throughput I/O,
//!   falling back to a readiness-based `mio` driver if `io_uring` is unavailable.
//!   Child process termination is efficiently monitored using `pidfd`.
//! - **macOS**: Uses a readiness-based model backed by `mio` (kqueue). Child process
//!   monitoring relies on the standard `waitpid` mechanism.

mod device;
mod driver;
mod event_loop;
mod handler;
mod interest;
mod result;

pub mod collections {
    mod bimap;

    pub use self::bimap::*;
}

pub mod integrations {
    pub mod bash;
    pub mod fish;
    pub mod nushell;
    pub mod posix;
    pub mod shell;
    pub mod zsh;
}

pub mod drivers {
    #[cfg(target_os = "linux")]
    mod completion;
    mod readiness;

    #[cfg(target_os = "linux")]
    pub use self::completion::*;
    pub use self::readiness::*;
}

pub use self::device::*;
pub use self::driver::*;
pub use self::event_loop::*;
pub use self::handler::*;
pub use self::integrations::shell::*;
pub use self::interest::*;
pub use self::result::*;

#[cfg(test)]
mod tests {
    mod bimap;
    mod common;
    mod device;
    mod event_loop;
    mod shell;
}
