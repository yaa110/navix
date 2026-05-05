use crate::gui::Context;
use std::process;
use winit::{
    application::ApplicationHandler,
    event::{ElementState, KeyEvent, SurfaceSizeWriter, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::{Key, NamedKey},
    window::WindowId,
};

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
            WindowEvent::ScaleFactorChanged {
                scale_factor,
                surface_size_writer,
            } => self.scale(scale_factor, surface_size_writer),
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

    fn scale(&mut self, scale_factor: f64, mut surface_size_writer: SurfaceSizeWriter) {
        let ctx = self.ctx.as_mut().unwrap();
        ctx.renderer.scale_factor = scale_factor;
        if let Err(err) = surface_size_writer.request_surface_size(ctx.window.surface_size()) {
            tracing::error!(
                error = %err, scale_factor = scale_factor,
                "failed to request new surface size"
            );
        }
        ctx.window.request_redraw();
    }

    fn on_keyboard(&mut self, event_loop: &dyn ActiveEventLoop, event: KeyEvent) {
        // TODO it is temp
        if event.logical_key == Key::Named(NamedKey::Escape) && event.state == ElementState::Pressed
        {
            event_loop.exit();
        }
    }
}
