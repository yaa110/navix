pub mod cmd {
    mod args;
    mod terminal;

    pub use self::args::*;
    pub use self::terminal::*;
}

pub mod manifest {
    mod config;
    mod kind;
    mod spec;
    mod theme;
    mod theme_impl;

    pub use self::config::*;
    pub use self::kind::*;
    pub use self::spec::*;
    pub use self::theme::*;
}

pub mod gui {
    mod app;
    mod chrome;
    mod context;
    mod renderer;

    pub mod handlers {
        mod appearance;
        mod close;
        mod focused;
        mod keyboard;
        mod mouse;
        mod occluded;
        mod redraw;
        mod resize;
        mod scale_factor;

        pub use self::appearance::*;
        pub use self::close::*;
        pub use self::focused::*;
        pub use self::keyboard::*;
        pub use self::mouse::*;
        pub use self::occluded::*;
        pub use self::redraw::*;
        pub use self::resize::*;
        pub use self::scale_factor::*;
    }

    pub mod text {
        mod atlas;
        mod vertex;
        mod pipeline;

        pub use self::atlas::*;
        pub use self::vertex::*;
        pub use self::pipeline::*;
    }

    pub mod decorations {
        mod button;
        mod overflow;
        mod state;
        mod toolbar;

        pub use self::button::*;
        pub use self::overflow::*;
        pub use self::state::*;
        pub use self::toolbar::*;
    }

    pub use self::app::*;
    pub use self::chrome::*;
    pub use self::context::*;
    pub use self::renderer::*;
}

mod utils {
    pub mod color;
    pub mod log;
}

pub use self::utils::*;
