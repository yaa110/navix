use crate::engine::Renderer;
use winit::{
    event_loop::ActiveEventLoop,
    window::{Window, WindowAttributes, WindowButtons},
};

pub struct Context {
    pub is_visible: bool,
    pub window: Box<dyn Window>,
    pub renderer: Renderer,
}

impl Context {
    pub fn new(event_loop: &dyn ActiveEventLoop) -> anyhow::Result<Self> {
        let window = event_loop.create_window(
            WindowAttributes::default()
                .with_title(env!("CARGO_PKG_NAME"))
                .with_enabled_buttons(WindowButtons::empty())
                .with_transparent(false)
                .with_resizable(true)
                .with_decorations(false)
                .with_visible(false),
        )?;
        let renderer =
            pollster::block_on(Renderer::new(event_loop.owned_display_handle(), &window))?;

        Ok(Self {
            is_visible: false,
            window,
            renderer,
        })
    }
}
