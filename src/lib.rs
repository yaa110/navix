pub mod cmd {
    mod args;
    mod terminal;

    pub use self::args::*;
    pub use self::terminal::*;
}

#[allow(clippy::module_inception)]
pub mod config {
    mod config;
    pub use self::config::*;
}

pub mod utils {
    pub mod log;
}

pub mod gui {
    mod app;
    pub use self::app::*;
}
