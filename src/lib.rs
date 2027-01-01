pub mod cmd {
    mod args;
    mod debug;
    mod terminal;

    pub use self::{args::*, debug::*, terminal::*};
}

pub mod manifest {
    mod config;
    mod keymap;
    mod kind;
    mod linux_machine;
    mod quick_terminal;
    mod spec;
    mod theme;
    mod theme_impl;

    pub use self::{
        config::*, keymap::*, kind::*, linux_machine::*, quick_terminal::*, spec::*, theme::*,
    };
}

pub mod gui {
    mod app;
    mod context;
    mod fonts;
    #[cfg(target_os = "macos")]
    pub mod native_menu;
    pub mod profile;
    pub mod session;

    pub mod widgets {
        mod floating_pane;
        mod menu;
        mod pane;
        mod scrollbar;
        mod tab;
        mod text_input;

        pub use self::{floating_pane::*, menu::*, pane::*, scrollbar::*, tab::*, text_input::*};
    }

    pub mod handlers {
        mod action;
        mod close;
        mod focused;
        mod helix;
        mod hit;
        mod keyboard;
        mod mouse;
        mod occluded;
        mod redraw;
        mod resize;
        mod scale_factor;
        mod screenshot;
        mod search;
        mod shortcuts;
        mod theme;
        mod wheel;

        pub use self::{
            action::*, close::*, focused::*, helix::*, hit::*, keyboard::*, mouse::*, occluded::*,
            redraw::*, resize::*, scale_factor::*, screenshot::*, search::*, shortcuts::*,
            theme::*, wheel::*,
        };
    }

    pub mod text {
        mod atlas;
        mod bindings;
        mod drawer;
        mod fallback;
        mod pipeline;
        mod renderer;
        mod shapes;
        mod vertex;

        pub use self::{atlas::*, bindings::*, drawer::*, pipeline::*, renderer::*, vertex::*};
        pub(crate) use self::{
            fallback::SystemFallback,
            shapes::{push_quad, push_rounded_rect, push_top_left_rounded_rect},
        };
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
        mod theme_colors;
        mod toolbar;

        pub use self::{
            button::*, floating_pane::*, menu::*, new_tab::*, overflow::*, pane::*, screen::*,
            scrollbar::*, state::*, tab::*, theme_colors::*, toolbar::*,
        };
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

            pub use self::{floating_pane::*, menu::*, pane::*, tab::*};
        }

        pub mod components {
            pub mod floating_pane {
                mod bindings;
                mod drawer;
                mod pipeline;
                mod renderer;

                pub use self::{bindings::*, drawer::*, pipeline::*, renderer::*};
            }

            pub mod pane {
                mod bindings;
                mod drawer;
                mod pipeline;
                mod renderer;
                mod text;
                mod vertex;

                pub use self::{
                    bindings::*, drawer::*, pipeline::*, renderer::*, text::*, vertex::*,
                };
            }

            pub mod menu {
                mod bindings;
                mod drawer;
                mod pipeline;
                mod renderer;
                mod text;

                pub use self::{bindings::*, drawer::*, pipeline::*, renderer::*, text::*};
            }

            pub mod chrome {
                mod bindings;
                mod drawer;
                mod pipeline;
                mod renderer;

                pub use self::{bindings::*, drawer::*, pipeline::*, renderer::*};
            }

            pub mod tab {
                mod bindings;
                mod drawer;
                mod pipeline;
                mod renderer;
                mod text;
                mod vertex;

                pub use self::{
                    bindings::*, drawer::*, pipeline::*, renderer::*, text::*, vertex::*,
                };
            }

            pub mod helix_text {
                mod text;

                pub use self::text::*;
            }

            pub mod term {
                mod bindings;
                mod blocks;
                mod dirty;
                mod drawer;
                mod overlay;
                mod pipeline;
                mod renderer;
                mod shaper;
                mod vertex;

                pub use self::{
                    bindings::*, blocks::*, dirty::*, drawer::*, overlay::*, pipeline::*,
                    renderer::*, shaper::*, vertex::*,
                };
            }
        }

        pub use self::{display::*, engine::*, listener::*, renderer::*};
    }

    pub use self::{app::*, context::*, fonts::*, profile::*};
}

pub use navix_settings as settings;

pub mod linux_vm;

pub mod quick_terminal {
    pub mod animation;
    pub mod autostart;
    pub mod controller;
    pub mod events;
    pub mod geometry;
    pub mod ipc;
    pub mod paths;

    pub mod platform {
        #[cfg(target_os = "linux")]
        mod linux;
        #[cfg(target_os = "macos")]
        mod macos;
        mod platform_support;

        #[cfg(target_os = "linux")]
        pub use self::linux::*;
        #[cfg(target_os = "macos")]
        pub use self::macos::*;
        pub use self::platform_support::*;
    }

    pub mod process;
    pub mod runtime;
}

pub mod settings_host;

mod utils {
    pub mod click;
    pub mod clipboard;
    pub mod color;
    pub mod log;

    pub mod collections {
        mod queue;
        mod ring;

        pub use self::{queue::*, ring::*};
    }
}

pub mod term {
    mod alt;
    mod charset;
    mod grid;
    mod keyboard;
    mod modes;

    pub mod pty {
        mod context;
        mod handle;
        mod pool;
        mod request;
        mod shell;
        mod worker;

        pub use self::{context::*, handle::*, pool::*, request::*, shell::*, worker::*};
    }

    pub mod bidi;
    pub mod helix;
    pub mod notify;
    pub mod url;

    pub mod scrollback {
        mod buffer;
        mod cell;
        mod iterator;
        mod page;
        mod reflow;
        mod width_tables;

        pub use self::{buffer::*, cell::*, iterator::*, page::*, reflow::*};
    }

    pub mod vte {
        pub mod apc;
        pub mod csi {
            pub mod cursor;
            pub mod dispatch;
            pub mod erase;
            pub mod keyboard;
            pub mod mode;
            pub mod params;
            pub mod sgr;
            pub mod window;

            pub use self::dispatch::{base64_decode, dispatch};
        }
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
        pub mod xtgettcap;

        pub mod state {
            mod clipboard;
            mod color;
            mod cursor;
            mod graphics;
            mod grid;
            mod hyperlink;
            mod mouse;
            mod output;
            mod parser;
            mod shell;
            mod window;

            pub use self::{
                clipboard::*, color::*, cursor::*, graphics::*, grid::*, hyperlink::*, mouse::*,
                output::*, parser::*, shell::*, window::*,
            };
        }
    }

    pub use self::{alt::*, charset::*, grid::*, keyboard::*, modes::*};
}

pub use self::utils::*;

#[cfg(test)]
mod tests {
    mod click;
    mod color;
    #[cfg(target_os = "macos")]
    mod linux_vm;
    mod manifest;
    mod pty;
    mod queue;
    mod quick_bootstrap;
    mod quick_ipc;
    mod quick_lifecycle;
    mod quick_platform;
    mod quick_primitives;
    mod quick_profile;
    mod quick_runtime;
    mod ring;
    mod settings_reload;
    mod settings_schema;
    mod settings_tab;
    mod settings_tui;
    mod shader;
    mod vte;
}
