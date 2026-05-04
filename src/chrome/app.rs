use std::process;

use winit::{
    application::ApplicationHandler,
    event::{ElementState, KeyEvent, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::{Key, NamedKey},
    window::{Window, WindowAttributes, WindowButtons, WindowId},
};

pub struct Context {
    window: Box<dyn Window>,
}

#[derive(Default)]
pub struct App {
    ctx: Option<Context>,
}

impl ApplicationHandler for App {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.ctx = Some(Context {
            window: event_loop
                .create_window(
                    WindowAttributes::default()
                        .with_title(env!("CARGO_PKG_NAME"))
                        .with_enabled_buttons(WindowButtons::empty())
                        .with_transparent(false)
                        .with_resizable(true)
                        .with_decorations(false), //TODO create an invisible window, render, then make it visible
                )
                .map_err(|err| {
                    tracing::error!(error = %err, "failed to create window");
                    process::exit(1);
                })
                .unwrap(),
        });
    }

    fn window_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        window_id: WindowId,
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
        self.ctx.as_ref().unwrap().window.request_redraw();
    }

    fn on_keyboard(&mut self, event_loop: &dyn ActiveEventLoop, event: KeyEvent) {
        // TODO it is temp
        if event.logical_key == Key::Named(NamedKey::Escape) && event.state == ElementState::Pressed
        {
            event_loop.exit();
        }
    }
}
