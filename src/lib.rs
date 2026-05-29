//! Core library for the Navix terminal emulator.
//!
//! This crate contains the main application logic, including the GUI,
//! configuration management, and terminal emulation drivers.

pub mod cmd {
    mod args;
    mod terminal;

    pub use self::args::*;
    pub use self::terminal::*;
}

pub mod manifest {
    mod config;
    mod keymap;
    mod kind;
    mod spec;
    mod theme;
    mod theme_impl;

    pub use self::config::*;
    pub use self::keymap::*;
    pub use self::kind::*;
    pub use self::spec::*;
    pub use self::theme::*;
}

pub mod gui {
    mod app;
    mod context;
    mod fonts;

    pub mod widgets {
        mod floating_pane;
        mod menu;
        mod pane;
        mod scrollbar;
        mod tab;

        pub use self::floating_pane::*;
        pub use self::menu::*;
        pub use self::pane::*;
        pub use self::scrollbar::*;
        pub use self::tab::*;
    }

    pub mod handlers {
        mod action;
        mod appearance;
        mod close;
        mod focused;
        mod hit;
        mod keyboard;
        mod mouse;
        mod occluded;
        mod redraw;
        mod resize;
        mod scale_factor;

        pub use self::action::*;
        pub use self::appearance::*;
        pub use self::close::*;
        pub use self::focused::*;
        pub use self::hit::*;
        pub use self::keyboard::*;
        pub use self::mouse::*;
        pub use self::occluded::*;
        pub use self::redraw::*;
        pub use self::resize::*;
        pub use self::scale_factor::*;
    }

    pub mod text {
        mod atlas;
        mod bindings;
        mod drawer;
        mod pipeline;
        mod renderer;
        mod vertex;

        pub use self::atlas::*;
        pub use self::bindings::*;
        pub use self::drawer::*;
        pub use self::pipeline::*;
        pub use self::renderer::*;
        pub use self::vertex::*;
    }

    pub mod uniforms {
        mod button;
        mod floating_pane;
        mod menu;
        mod new_tab;
        mod overflow;
        mod pane;
        mod screen;
        mod scrollbar;
        mod state;
        mod tab;
        mod toolbar;

        pub use self::button::*;
        pub use self::floating_pane::*;
        pub use self::menu::*;
        pub use self::new_tab::*;
        pub use self::overflow::*;
        pub use self::pane::*;
        pub use self::screen::*;
        pub use self::scrollbar::*;
        pub use self::state::*;
        pub use self::tab::*;
        pub use self::toolbar::*;
    }

    pub mod render {
        mod display;
        mod engine;
        mod listener;
        mod renderer;

        pub mod operators {
            mod floating_pane;
            mod menu;
            mod pane;
            mod tab;

            pub use self::floating_pane::*;
            pub use self::menu::*;
            pub use self::pane::*;
            pub use self::tab::*;
        }

        pub mod components {
            pub mod floating_pane {
                mod bindings;
                mod drawer;
                mod pipeline;
                mod renderer;

                pub use self::bindings::*;
                pub use self::drawer::*;
                pub use self::pipeline::*;
                pub use self::renderer::*;
            }

            pub mod pane {
                mod bindings;
                mod drawer;
                mod pipeline;
                mod renderer;
                mod text;
                mod vertex;

                pub use self::bindings::*;
                pub use self::drawer::*;
                pub use self::pipeline::*;
                pub use self::renderer::*;
                pub use self::text::*;
                pub use self::vertex::*;
            }

            pub mod menu {
                mod bindings;
                mod drawer;
                mod pipeline;
                mod renderer;
                mod text;

                pub use self::bindings::*;
                pub use self::drawer::*;
                pub use self::pipeline::*;
                pub use self::renderer::*;
                pub use self::text::*;
            }

            pub mod chrome {
                mod bindings;
                mod drawer;
                mod pipeline;
                mod renderer;

                pub use self::bindings::*;
                pub use self::drawer::*;
                pub use self::pipeline::*;
                pub use self::renderer::*;
            }

            pub mod tab {
                mod bindings;
                mod drawer;
                mod pipeline;
                mod renderer;
                mod text;
                mod vertex;

                pub use self::bindings::*;
                pub use self::drawer::*;
                pub use self::pipeline::*;
                pub use self::renderer::*;
                pub use self::text::*;
                pub use self::vertex::*;
            }
        }

        pub use self::display::*;
        pub use self::engine::*;
        pub use self::listener::*;
        pub use self::renderer::*;
    }

    pub use self::app::*;
    pub use self::context::*;
    pub use self::fonts::*;
}

mod utils {
    pub mod click;
    pub mod color;
    pub mod log;

    pub mod collections {
        mod queue;
        mod ring;

        pub use self::queue::*;
        pub use self::ring::*;
    }
}

pub mod term {
    mod cell;
    mod charset;
    mod grid;
    mod keyboard;
    mod modes;
    mod scrollback;

    pub mod pty {
        mod context;
        mod handle;
        mod pool;
        mod request;
        mod shell;
        mod worker;

        pub use self::context::*;
        pub use self::handle::*;
        pub use self::pool::*;
        pub use self::request::*;
        pub use self::shell::*;
        pub use self::worker::*;
    }

    pub mod vte {
        pub mod apc;
        pub mod csi;
        pub mod dcs;
        pub mod esc;
        pub mod handler;
        pub mod mode;
        pub mod osc;
        pub mod print;
        pub mod reset;
        pub mod response;
        pub mod sgr;
        pub mod types;
    }

    pub use self::cell::*;
    pub use self::charset::*;
    pub use self::grid::*;
    pub use self::keyboard::*;
    pub use self::modes::*;
    pub use self::scrollback::*;
}

pub use self::utils::*;

#[cfg(test)]
mod tests {
    mod cell;
    mod click;
    mod color;
    mod manifest;
    mod pty;
    mod queue;
    mod ring;
}
