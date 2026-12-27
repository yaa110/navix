use std::process;

use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow},
    window::WindowId,
};

use crate::{
    gui::{
        AppMode, Context,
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
///
/// Field order matters for Drop: `engine` MUST drop before `ctx` so all
/// `PtyHandle`s and `Arc<ThreadPool>` clones held by panes are released before
/// `ctx.pty_pool` runs `ThreadPool::shutdown()` while `ctx.window` is still
/// alive on the main thread.
pub struct App {
    engine: Option<Engine>,
    ctx: Option<Context>,
    conf_path: String,
    mode: AppMode,
    quick_events: Option<crate::quick_terminal::events::QuickEventQueue>,
}

impl ApplicationHandler for App {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        if self.ctx.is_some() && self.engine.is_some() {
            return;
        }
        let conf = match Config::new(self.conf_path.as_str()) {
            Ok(conf) => conf,
            Err(err) if matches!(self.mode, AppMode::Quick) => {
                tracing::warn!(
                    error = %err, path = self.conf_path.as_str(),
                    "failed to read quick terminal config, exiting helper"
                );
                event_loop.exit();
                return;
            },
            Err(err) => {
                tracing::warn!(
                    error = %err, path = self.conf_path.as_str(),
                    "failed to read config, falling back to the default config"
                );
                let mut default_conf = Config::default();
                default_conf.mutate();
                default_conf
            },
        };
        if matches!(self.mode, AppMode::Quick) && !conf.quick_terminal.enabled {
            event_loop.exit();
            return;
        }

        let ctx = Context::new_with_mode(conf, event_loop, self.mode)
            .map_err(|err| {
                tracing::error!(error = %err, "failed to create context");
                process::exit(1);
            })
            .unwrap();
        if matches!(self.mode, AppMode::Main)
            && let Err(err) = crate::quick_terminal::controller::sync_from_config(&self.conf_path)
        {
            tracing::warn!(error = %err, path = self.conf_path.as_str(), "failed to sync quick terminal lifecycle");
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if matches!(self.mode, AppMode::Quick)
            && let Err(err) =
                crate::quick_terminal::platform::configure_window(ctx.window.as_ref().as_ref())
        {
            tracing::warn!(error = %err, "failed to configure Quick Terminal window");
        }

        let engine = pollster::block_on(Engine::new(&ctx, event_loop.owned_display_handle()))
            .map_err(|err| {
                tracing::error!(error = %err, "failed to create engine");
                process::exit(1);
            })
            .unwrap();

        if let Some(events) = self.quick_events.clone() {
            events.bind_proxy(ctx.event_loop_proxy.clone());
        }
        self.ctx = Some(ctx);
        self.engine = Some(engine);

        let engine = self.engine.as_mut().expect("engine not initialized");
        let ctx = self.ctx.as_ref().expect("context not initialized");

        if !crate::gui::session::restore_session(ctx, engine) {
            engine.tab_create(ctx, None, env!("CARGO_PKG_NAME"), TabPosition::First);
        }

        RedrawRequestedHandler::handle(ctx, engine);
        if matches!(self.mode, AppMode::Main) {
            ctx.window.set_visible(true);
        }
    }

    fn proxy_wake_up(&mut self, event_loop: &dyn ActiveEventLoop) {
        if let Some(events) = self.quick_events.clone() {
            for event in events.drain() {
                match event {
                    crate::quick_terminal::events::QuickEvent::ReloadConfig => {
                        let conf_path = self.conf_path.clone();
                        if let (Some(ctx), Some(engine)) = (self.ctx.as_mut(), self.engine.as_mut())
                            && let Err(err) = ctx.reload_config(engine, &conf_path)
                        {
                            tracing::warn!(error = %err, path = conf_path.as_str(), "failed to reload quick terminal config");
                        }
                    },
                    crate::quick_terminal::events::QuickEvent::Shutdown
                    | crate::quick_terminal::events::QuickEvent::ShutdownAndClean => {
                        event_loop.exit();
                        return;
                    },
                    crate::quick_terminal::events::QuickEvent::Show
                    | crate::quick_terminal::events::QuickEvent::Hide
                    | crate::quick_terminal::events::QuickEvent::Toggle => {},
                }
            }
        }
        if let Some(ctx) = self.ctx.as_ref() {
            ctx.window.request_redraw();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::MouseWheel { delta, .. } => {
                let ctx = self.ctx.as_ref().expect("context not initialized");
                let engine = self.engine.as_mut().expect("engine not initialized");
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
                let ctx = self.ctx.as_mut().expect("context not initialized");
                let engine = self.engine.as_mut().expect("engine not initialized");
                PointerMovedHandler::handle(ctx, engine, position);
            },
            WindowEvent::PointerButton {
                state,
                button,
                position,
                ..
            } => {
                let ctx = self.ctx.as_mut().expect("context not initialized");
                let engine = self.engine.as_mut().expect("engine not initialized");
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
                let ctx = self.ctx.as_mut().expect("context not initialized");
                let engine = self.engine.as_mut().expect("engine not initialized");
                ModifiersChangedHandler::handle(ctx, engine, modifiers)
            },
            WindowEvent::KeyboardInput { event, .. } => {
                let ctx = self.ctx.as_mut().expect("context not initialized");
                let engine = self.engine.as_mut().expect("engine not initialized");
                KeyboardInputHandler::handle(
                    ctx,
                    engine,
                    event_loop,
                    self.conf_path.as_str(),
                    event,
                )
            },
            WindowEvent::CloseRequested => {
                let ctx = self.ctx.as_ref().expect("context not initialized");
                if let Some(engine) = self.engine.as_ref() {
                    crate::gui::session::save_session(engine);
                }
                CloseRequestedHandler::handle(ctx, event_loop)
            },
            WindowEvent::RedrawRequested => {
                let conf_path = self.conf_path.clone();
                let ctx = self.ctx.as_mut().expect("context not initialized");
                let engine = self.engine.as_mut().expect("engine not initialized");

                use crate::gui::render::operators::PaneOperator;
                engine.close_exited_panes(ctx, event_loop);

                // Live-reload while the singleton settings tab is open: the
                // `navix config` child writes the file, the parent notices the
                // mtime change on the next frame and applies it immediately.
                let settings_open = engine
                    .renderer
                    .chrome
                    .pipeline
                    .bindings
                    .tab_bar
                    .find_settings()
                    .is_some();
                if settings_open {
                    let mtime = std::fs::metadata(&conf_path)
                        .and_then(|m| m.modified())
                        .ok();
                    match engine.settings_config_mtime {
                        None => {
                            // First sample records the baseline (even when the config file
                            // does not exist yet) so the very first save triggers reload.
                            engine.settings_config_mtime = Some(mtime);
                        },
                        Some(prev) if prev != mtime => {
                            engine.settings_config_mtime = Some(mtime);
                            if let Err(err) = ctx.reload_config(engine, &conf_path) {
                                tracing::error!(error = %err, path = conf_path.as_str(), "failed to reload config after settings save");
                            }
                        },
                        _ => {},
                    }
                } else {
                    engine.settings_config_mtime = None;
                }

                if engine.renderer.chrome.pipeline.bindings.tab_bar.is_empty() {
                    return;
                }

                let resize_pending = engine.process_pending_resizes();
                if resize_pending {
                    engine.schedule_redraw_at(
                        std::time::Instant::now() + std::time::Duration::from_millis(16),
                    );
                }
                RedrawRequestedHandler::handle(ctx, engine)
            },
            WindowEvent::SurfaceResized(size) => {
                let ctx = self.ctx.as_mut().expect("context not initialized");
                let engine = self.engine.as_mut().expect("engine not initialized");
                SurfaceResizedHandler::handle(ctx, engine, size.width, size.height);
            },
            WindowEvent::ScaleFactorChanged {
                scale_factor,
                surface_size_writer,
            } => {
                let ctx = self.ctx.as_mut().expect("context not initialized");
                let engine = self.engine.as_mut().expect("engine not initialized");
                ScaleFactorChangedHandler::handle(ctx, engine, scale_factor, surface_size_writer)
            },
            WindowEvent::Occluded(occluded) => OccludedHandler::handle(self.as_ref(), occluded),
            WindowEvent::Focused(focused) => {
                let ctx = self.ctx.as_mut().expect("context not initialized");
                let engine = self.engine.as_mut().expect("engine not initialized");
                FocusedHandler::handle(ctx, engine, focused)
            },
            WindowEvent::DragDropped { id, .. } => {
                let _ =
                    event_loop.fetch_data_transfer(id, &winit::data_transfer::TypeHint::UriList);
            },
            WindowEvent::DataTransferReceived { value, .. } => {
                let Ok(uris) = value.try_as_uris() else {
                    return;
                };
                let engine = self.engine.as_ref().expect("engine not initialized");
                let mut escaped = String::new();
                for uri in uris {
                    let raw = uri.strip_prefix("file://").unwrap_or(&uri);
                    let path = percent_decode(raw);
                    if !escaped.is_empty() {
                        escaped.push(' ');
                    }
                    escaped.push('\'');
                    escaped.push_str(&path.replace('\'', "'\\''"));
                    escaped.push('\'');
                }
                if !escaped.is_empty() {
                    let fp_visible = engine
                        .renderer
                        .floating_pane
                        .pipeline
                        .bindings
                        .floating_pane
                        .is_visible;
                    if fp_visible && let Some(ref pty) = engine.floating_pane_pty {
                        pty.write(escaped.as_bytes());
                    } else {
                        for pty in engine
                            .renderer
                            .chrome
                            .pipeline
                            .bindings
                            .tab_bar
                            .active_ptys()
                        {
                            pty.write(escaped.as_bytes());
                        }
                    }
                }
            },
            WindowEvent::ThemeChanged(theme) => {
                tracing::debug!(?theme, "system theme changed");
                let ctx = self.ctx.as_mut().expect("context not initialized");
                let engine = self.engine.as_mut().expect("engine not initialized");
                ThemeChangedHandler::handle(ctx, engine, theme)
            },
            _ => (),
        }
    }

    fn about_to_wait(&mut self, event_loop: &dyn ActiveEventLoop) {
        if event_loop.exiting() {
            return;
        }
        let (Some(ctx), Some(engine)) = (self.ctx.as_ref(), self.engine.as_mut()) else {
            return;
        };
        if let Some(deadline) = engine.next_redraw_at {
            let now = std::time::Instant::now();
            if now >= deadline {
                engine.next_redraw_at = None;
                ctx.window.request_redraw();
                event_loop.set_control_flow(ControlFlow::Wait);
            } else {
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
            }
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

impl App {
    /// Creates a new main-window application instance.
    pub fn new(conf_path: String) -> Self {
        Self::new_with_mode(conf_path, AppMode::Main)
    }

    /// Creates an application instance for the requested window mode.
    pub fn new_with_mode(conf_path: String, mode: AppMode) -> Self {
        Self::new_with_mode_and_events(conf_path, mode, None)
    }

    /// Creates an application instance with an optional Quick IPC queue.
    pub fn new_with_mode_and_events(
        conf_path: String,
        mode: AppMode,
        quick_events: Option<crate::quick_terminal::events::QuickEventQueue>,
    ) -> Self {
        Self {
            ctx: None,
            engine: None,
            conf_path,
            mode,
            quick_events,
        }
    }
}

impl AsRef<Context> for App {
    fn as_ref(&self) -> &Context {
        self.ctx.as_ref().expect("context not initialized")
    }
}

impl AsMut<Context> for App {
    fn as_mut(&mut self) -> &mut Context {
        self.ctx.as_mut().expect("context not initialized")
    }
}

impl AsRef<Engine> for App {
    fn as_ref(&self) -> &Engine {
        self.engine.as_ref().expect("engine not initialized")
    }
}

impl AsMut<Engine> for App {
    fn as_mut(&mut self) -> &mut Engine {
        self.engine.as_mut().expect("engine not initialized")
    }
}

/// Decodes `%XX` sequences in a `file://` URI path into UTF-8.
fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
