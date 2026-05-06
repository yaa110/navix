use std::sync::Arc;

use crate::{gui::Renderer, manifest::Config};
use winit::{
    event_loop::ActiveEventLoop,
    window::{Window, WindowAttributes, WindowButtons},
};

pub struct Context {
    pub config: Config,
    pub window: Arc<Box<dyn Window>>,
    pub renderer: Renderer,
    pub screen: Screen,
}

pub struct Screen {
    pub scale_factor: f64,
    pub width: u32,
    pub height: u32,
}

impl Context {
    pub fn new(conf: Config, event_loop: &dyn ActiveEventLoop) -> anyhow::Result<Self> {
        let window = Arc::new(
            event_loop.create_window(
                WindowAttributes::default()
                    .with_title(env!("CARGO_PKG_NAME"))
                    .with_enabled_buttons(WindowButtons::empty())
                    .with_transparent(false)
                    .with_resizable(true)
                    .with_decorations(false),
            )?,
        );

        let screen = Screen {
            scale_factor: window.scale_factor(),
            width: window.surface_size().width.max(1),
            height: window.surface_size().height.max(1),
        };

        let renderer = pollster::block_on(Renderer::new(
            event_loop.owned_display_handle(),
            window.clone(),
            &screen,
            &conf.theme,
        ))?;

        Ok(Self {
            config: conf,
            screen,
            window,
            renderer,
        })
    }
}
