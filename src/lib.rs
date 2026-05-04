pub mod cmd {
    mod args;
    mod terminal;

    pub use self::args::*;
    pub use self::terminal::*;
}

pub mod config {
    mod config;
    pub use self::config::*;
}

pub mod utils {
    pub mod log;
}

pub mod chrome {
    mod app;
    pub use self::app::*;
}
