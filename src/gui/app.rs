use std::process;

use winit::{
    application::ApplicationHandler, event::WindowEvent, event_loop::ActiveEventLoop,
    window::WindowId,
};

use crate::{
    gui::{
        Context,
        handlers::{
            CloseRequestedHandler, FocusedHandler, KeyboardInputHandler, ModifiersChangedHandler,
            MouseWheelHandler, OccludedHandler, PointerButtonHandler, PointerMovedHandler,
            RedrawRequestedHandler, ScaleFactorChangedHandler, SurfaceResizedHandler,
            ThemeChangedHandler,
        },
        render::{Engine, operators::TabOperator},
    },
    manifest::{Config, Spec, TabPosition},
};

/// Main application handler for the GUI event loop.
pub struct App {
    ctx: Option<Context>,
    engine: Option<Engine>,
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

        let ctx = Context::new(conf, event_loop)
            .map_err(|err| {
                tracing::error!(error = %err, "failed to create context");
                process::exit(1);
            })
            .unwrap();

        let engine = pollster::block_on(Engine::new(&ctx, event_loop.owned_display_handle()))
            .map_err(|err| {
                tracing::error!(error = %err, "failed to create engine");
                process::exit(1);
            })
            .unwrap();

        self.ctx = Some(ctx);
        self.engine = Some(engine);

        let engine = unsafe { self.engine.as_mut().unwrap_unchecked() };
        let ctx = unsafe { self.ctx.as_ref().unwrap_unchecked() };

        engine.tab_create(ctx, None, env!("CARGO_PKG_NAME"), TabPosition::First);

        RedrawRequestedHandler::handle(self.as_ref(), self.as_ref());
        ctx.window.set_visible(true);
    }

    // TODO handle file drag into the window (can be used by some cli tools)
    fn window_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::MouseWheel { delta, .. } => {
                let ctx = unsafe { self.ctx.as_ref().unwrap_unchecked() };
                let engine = unsafe { self.engine.as_mut().unwrap_unchecked() };
                let pos = engine
                    .renderer
                    .chrome
                    .pipeline
                    .bindings
                    .state
                    .mouse_position;
                MouseWheelHandler::handle(
                    ctx,
                    engine,
                    delta,
                    winit::dpi::PhysicalPosition::new(pos[0] as f64, pos[1] as f64),
                );
            },
            WindowEvent::PointerMoved { position, .. } => {
                let ctx = unsafe { self.ctx.as_mut().unwrap_unchecked() };
                let engine = unsafe { self.engine.as_mut().unwrap_unchecked() };
                PointerMovedHandler::handle(ctx, engine, position);
            },
            WindowEvent::PointerButton {
                state,
                button,
                position,
                ..
            } => {
                let ctx = unsafe { self.ctx.as_mut().unwrap_unchecked() };
                let engine = unsafe { self.engine.as_mut().unwrap_unchecked() };
                PointerButtonHandler::handle(
                    ctx,
                    engine,
                    event_loop,
                    self.conf_path.as_str(),
                    state,
                    button,
                    position,
                );
            },
            WindowEvent::ModifiersChanged(modifiers) => {
                ModifiersChangedHandler::handle(self.as_mut(), modifiers)
            },
            WindowEvent::KeyboardInput { event, .. } => {
                let ctx = unsafe { self.ctx.as_mut().unwrap_unchecked() };
                let engine = unsafe { self.engine.as_mut().unwrap_unchecked() };
                KeyboardInputHandler::handle(
                    ctx,
                    engine,
                    event_loop,
                    self.conf_path.as_str(),
                    event,
                )
            },
            WindowEvent::CloseRequested => {
                let ctx = unsafe { self.ctx.as_ref().unwrap_unchecked() };
                CloseRequestedHandler::handle(ctx, event_loop)
            },
            WindowEvent::RedrawRequested => {
                {
                    let engine = unsafe { self.engine.as_mut().unwrap_unchecked() };
                    engine.process_pending_resizes();
                }
                RedrawRequestedHandler::handle(self.as_ref(), self.as_ref())
            },
            WindowEvent::SurfaceResized(size) => {
                let ctx = unsafe { self.ctx.as_mut().unwrap_unchecked() };
                let engine = unsafe { self.engine.as_mut().unwrap_unchecked() };
                SurfaceResizedHandler::handle(ctx, engine, size.width, size.height);
            },
            WindowEvent::ScaleFactorChanged {
                scale_factor,
                surface_size_writer,
            } => {
                let ctx = unsafe { self.ctx.as_mut().unwrap_unchecked() };
                let engine = unsafe { self.engine.as_mut().unwrap_unchecked() };
                ScaleFactorChangedHandler::handle(ctx, engine, scale_factor, surface_size_writer)
            },
            WindowEvent::Occluded(occluded) => OccludedHandler::handle(self.as_ref(), occluded),
            WindowEvent::Focused(focused) => {
                let ctx = unsafe { self.ctx.as_ref().unwrap_unchecked() };
                let engine = unsafe { self.engine.as_mut().unwrap_unchecked() };
                FocusedHandler::handle(ctx, engine, focused)
            },
            WindowEvent::ThemeChanged(theme) => {
                tracing::debug!(?theme, "system theme changed");
                let ctx = unsafe { self.ctx.as_mut().unwrap_unchecked() };
                let engine = unsafe { self.engine.as_mut().unwrap_unchecked() };
                ThemeChangedHandler::handle(ctx, engine, theme)
            },
            _ => (),
        }
    }
}

impl App {
    /// Creates a new application instance with the specified configuration path.
    pub fn new(conf_path: String) -> Self {
        Self {
            ctx: None,
            engine: None,
            conf_path,
        }
    }
}

impl AsRef<Context> for App {
    fn as_ref(&self) -> &Context {
        unsafe { self.ctx.as_ref().unwrap_unchecked() }
    }
}

impl AsMut<Context> for App {
    fn as_mut(&mut self) -> &mut Context {
        unsafe { self.ctx.as_mut().unwrap_unchecked() }
    }
}

impl AsRef<Engine> for App {
    fn as_ref(&self) -> &Engine {
        unsafe { self.engine.as_ref().unwrap_unchecked() }
    }
}

impl AsMut<Engine> for App {
    fn as_mut(&mut self) -> &mut Engine {
        unsafe { self.engine.as_mut().unwrap_unchecked() }
    }
}
