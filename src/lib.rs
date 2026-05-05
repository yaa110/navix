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

    pub mod handlers {
        mod close;
        mod keyboard;
        mod redraw;
        mod resize;
        mod scale_factor;

        pub use self::close::*;
        pub use self::keyboard::*;
        pub use self::redraw::*;
        pub use self::resize::*;
        pub use self::scale_factor::*;
    }

    pub use self::app::*;
    pub use self::context::*;
}

pub mod engine {
    mod renderer;

    pub use self::renderer::*;
}
