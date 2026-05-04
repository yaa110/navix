use crate::gui::Renderer;
use std::process;
use winit::{
    application::ApplicationHandler,
    event::{ElementState, KeyEvent, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::{Key, NamedKey},
    window::{Window, WindowAttributes, WindowButtons, WindowId},
};

pub struct Context {
    is_visible: bool,
    window: Box<dyn Window>,
    renderer: Renderer,
}

#[derive(Default)]
pub struct App {
    ctx: Option<Context>,
}

impl ApplicationHandler for App {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.ctx = Some(
            Context::new(event_loop)
                .map_err(|err| {
                    tracing::error!(error = %err, "failed to create context");
                    process::exit(1);
                })
                .unwrap(),
        );

        // EXPLICITLY force the WindowEvent::RedrawRequested to fire.
        self.ctx.as_ref().unwrap().window.request_redraw();
    }

    fn window_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::KeyboardInput { event, .. } => self.on_keyboard(event_loop, event),
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => self.redraw(),
            _ => (),
        }
    }
}

impl App {
    fn redraw(&mut self) {
        let ctx = self.ctx.as_mut().unwrap();

        // TODO render should happen here

        if !ctx.is_visible {
            ctx.is_visible = true;
            ctx.window.set_visible(true);
        }
    }

    fn on_keyboard(&mut self, event_loop: &dyn ActiveEventLoop, event: KeyEvent) {
        // TODO it is temp
        if event.logical_key == Key::Named(NamedKey::Escape) && event.state == ElementState::Pressed
        {
            event_loop.exit();
        }
    }
}

impl Context {
    fn new(event_loop: &dyn ActiveEventLoop) -> anyhow::Result<Self> {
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
