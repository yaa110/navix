mod bimap;
mod device;
mod driver;
mod event_loop;
mod handler;
pub mod integrations {
    pub mod bash;
    pub mod fish;
    pub mod posix;
    pub mod shell;
    pub mod zsh;
}
mod interest;
mod result;

pub mod drivers {
    #[cfg(target_os = "linux")]
    mod completion;
    mod readiness;

    #[cfg(target_os = "linux")]
    pub use self::completion::*;
    pub use self::readiness::*;
}

pub(crate) use self::bimap::*;
pub use self::device::*;
pub use self::driver::*;
pub use self::event_loop::*;
pub use self::handler::*;
pub use self::integrations::shell::*;
pub use self::interest::*;
pub use self::result::*;
