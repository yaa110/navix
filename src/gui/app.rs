use crate::gui::{
    Context,
    handlers::{
        CloseRequestedHandler, KeyboardInputHandler, RedrawRequestedHandler,
        ScaleFactorChangedHandler, SurfaceResizedHandler,
    },
};
use std::{
    ops::{Deref, DerefMut},
    process,
};
use winit::{
    application::ApplicationHandler, event::WindowEvent, event_loop::ActiveEventLoop,
    window::WindowId,
};

#[derive(Default)]
pub struct App(Option<Context>);

impl ApplicationHandler for App {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.0 = Some(
            Context::new(event_loop)
                .map_err(|err| {
                    tracing::error!(error = %err, "failed to create context");
                    process::exit(1);
                })
                .unwrap(),
        );

        // EXPLICITLY force the WindowEvent::RedrawRequested to fire.
        self.window.request_redraw();
    }

    fn window_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::KeyboardInput { event, .. } => {
                KeyboardInputHandler::handle(self, event_loop, event)
            }
            WindowEvent::CloseRequested => CloseRequestedHandler::handle(self, event_loop),
            WindowEvent::RedrawRequested => RedrawRequestedHandler::handle(self),
            WindowEvent::SurfaceResized(size) => {
                SurfaceResizedHandler::handle(self, size.width, size.height);
            }
            WindowEvent::ScaleFactorChanged {
                scale_factor,
                surface_size_writer,
            } => ScaleFactorChangedHandler::handle(self, scale_factor, surface_size_writer),
            _ => (),
        }
    }
}

impl Deref for App {
    type Target = Context;

    fn deref(&self) -> &Self::Target {
        unsafe { self.0.as_ref().unwrap_unchecked() }
    }
}

impl DerefMut for App {
    fn deref_mut(&mut self) -> &mut Self::Target {
        unsafe { self.0.as_mut().unwrap_unchecked() }
    }
}
