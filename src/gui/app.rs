use crate::{
    gui::{
        Context,
        handlers::{
            CloseRequestedHandler, FocusedHandler, KeyboardInputHandler, OccludedHandler,
            RedrawRequestedHandler, ScaleFactorChangedHandler, SurfaceResizedHandler,
        },
    },
    manifest::{Config, Spec},
};
use std::{
    ops::{Deref, DerefMut},
    process,
};
use winit::{
    application::ApplicationHandler, event::WindowEvent, event_loop::ActiveEventLoop,
    window::WindowId,
};

pub struct App {
    ctx: Option<Context>,
    conf_path: String,
}

impl ApplicationHandler for App {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        let conf = Config::new(self.conf_path.as_str())
            .map_err(|err| {
                tracing::warn!(
                    error = %err, path = self.conf_path.as_str(),
                    "failed to read config, falling back to the default config"
                );
            })
            .unwrap_or_default();

        self.ctx = Some(
            Context::new(conf, event_loop)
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
            WindowEvent::Occluded(occluded) => OccludedHandler::handle(self, occluded),
            WindowEvent::Focused(focused) => FocusedHandler::handle(self, focused),
            _ => (),
        }
    }
}

impl Deref for App {
    type Target = Context;

    fn deref(&self) -> &Self::Target {
        unsafe { self.ctx.as_ref().unwrap_unchecked() }
    }
}

impl DerefMut for App {
    fn deref_mut(&mut self) -> &mut Self::Target {
        unsafe { self.ctx.as_mut().unwrap_unchecked() }
    }
}

impl App {
    pub fn new(conf_path: String) -> Self {
        Self {
            ctx: None,
            conf_path,
        }
    }
}
