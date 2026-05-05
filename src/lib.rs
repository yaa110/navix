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
    mod context;

    pub use self::app::*;
    pub use self::context::*;
}

pub mod engine {
    mod renderer;

    pub use self::renderer::*;
}
