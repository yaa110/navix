use std::{
    fs, panic,
    panic::AssertUnwindSafe,
    process,
    time::{Duration, Instant},
};

use tracing::{debug, error, warn};
use winit::{
    application::ApplicationHandler,
    data_transfer::TypeHint,
    dpi::PhysicalPosition,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow},
    window::WindowId,
};

#[cfg(target_os = "macos")]
use crate::gui::handlers::ActionHandler;
#[cfg(target_os = "macos")]
use crate::gui::native_menu::{self, NativeMenuEvent};
use crate::{
    gui::{
        AppMode, Context, handlers,
        handlers::{
            CloseRequestedHandler, FocusedHandler, KeyboardInputHandler, ModifiersChangedHandler,
            MouseWheelHandler, OccludedHandler, PointerButtonHandler, PointerMovedHandler,
            RedrawRequestedHandler, ScaleFactorChangedHandler, SurfaceResizedHandler,
            ThemeChangedHandler,
        },
        render::{Engine, operators::TabOperator},
        session,
    },
    manifest::{Config, Spec, TabPosition},
    quick_terminal::{
        controller,
        events::QuickEventQueue,
        paths, platform, runtime,
        runtime::{EmptyWindowAction, QuickRuntime},
    },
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
    quick_events: Option<QuickEventQueue>,
    quick_runtime: Option<QuickRuntime>,
    quick_watchdog: Option<controller::QuickWatchdog>,
}

impl ApplicationHandler for App {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        if self.ctx.is_some() && self.engine.is_some() {
            return;
        }
        let conf = match Config::new(self.conf_path.as_str()) {
            Ok(conf) => conf,
            Err(err) if matches!(self.mode, AppMode::Quick) => {
                warn!(
                    error = %err, path = self.conf_path.as_str(),
                    "failed to read quick terminal config, exiting helper"
                );
                event_loop.exit();
                return;
            },
            Err(err) => {
                warn!(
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

        let mut ctx = Context::new_with_mode(conf, event_loop, self.mode)
            .map_err(|err| {
                error!(error = %err, "failed to create context");
                process::exit(1);
            })
            .unwrap();
        if matches!(self.mode, AppMode::Main)
            && let Err(err) = controller::sync_from_config(&self.conf_path)
        {
            warn!(error = %err, path = self.conf_path.as_str(), "failed to sync quick terminal lifecycle");
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if matches!(self.mode, AppMode::Quick)
            && let Err(err) = platform::configure_window(ctx.window.as_ref().as_ref())
        {
            warn!(error = %err, "failed to configure Quick Terminal window");
        }
        #[cfg(target_os = "macos")]
        if matches!(self.mode, AppMode::Main)
            && !native_menu::install_main_menu(ctx.event_loop_proxy.clone(), &ctx.config.keymap)
        {
            warn!("failed to install macOS main menu items");
        }

        let engine = pollster::block_on(Engine::new(&ctx, event_loop.owned_display_handle()))
            .map_err(|err| {
                error!(error = %err, "failed to create engine");
                process::exit(1);
            })
            .unwrap();
        #[cfg(target_os = "macos")]
        native_menu::prewarm_overflow_menu(&ctx);

        if matches!(self.mode, AppMode::Quick) && self.quick_events.is_none() {
            let queue = QuickEventQueue::new();
            queue.bind_proxy(ctx.event_loop_proxy.clone());
            self.quick_events = Some(queue);
        }
        if let Some(events) = self.quick_events.clone() {
            events.bind_proxy(ctx.event_loop_proxy.clone());
        }
        ctx.quick_events = self.quick_events.clone();
        self.ctx = Some(ctx);
        self.engine = Some(engine);
        if matches!(self.mode, AppMode::Main) && self.quick_watchdog.is_none() {
            self.quick_watchdog = Some(controller::spawn_watchdog(&self.conf_path));
        }

        let engine = self.engine.as_mut().expect("engine not initialized");
        let ctx = self.ctx.as_ref().expect("context not initialized");
        engine.loaded_config_mtime = fs::metadata(&self.conf_path)
            .and_then(|m| m.modified())
            .ok();

        if !session::restore_session(ctx, engine, &self.conf_path) {
            engine.tab_create(ctx, None, env!("CARGO_PKG_NAME"), TabPosition::First);
        }

        #[cfg(target_os = "macos")]
        if matches!(self.mode, AppMode::Main) {
            crate::linux_vm::client::start_gui_control_server(ctx.event_loop_proxy.clone());
            crate::linux_vm::client::spawn_startup_lifecycle(
                self.conf_path.clone(),
                ctx.config.linux_machine.clone(),
                engine.has_linux_tabs(),
                ctx.event_loop_proxy.clone(),
            );
        }

        if matches!(self.mode, AppMode::Quick) {
            let Some(paths) = paths::quick_paths() else {
                error!("unable to resolve quick terminal data directory");
                event_loop.exit();
                return;
            };
            let events = self.quick_events.clone().unwrap_or_default();
            match QuickRuntime::new(
                self.ctx.as_ref().expect("context not initialized"),
                self.engine.as_mut().expect("engine not initialized"),
                paths,
                events,
                self.conf_path.clone(),
            ) {
                Ok(runtime) => self.quick_runtime = Some(runtime),
                Err(err) => {
                    error!(error = %err, "failed to initialize quick terminal runtime");
                    event_loop.exit();
                    return;
                },
            }
            let ctx = self.ctx.as_mut().expect("context not initialized");
            let engine = self.engine.as_mut().expect("engine not initialized");
            if let Some(runtime) = self.quick_runtime.as_mut()
                && runtime.drain_events(ctx, engine, event_loop)
            {
                return;
            }
        }

        let engine = self.engine.as_mut().expect("engine not initialized");
        let ctx = self.ctx.as_ref().expect("context not initialized");
        engine.loaded_config_mtime = fs::metadata(&self.conf_path)
            .and_then(|m| m.modified())
            .ok();
        RedrawRequestedHandler::handle(ctx, engine);
        if matches!(self.mode, AppMode::Main) {
            ctx.window.set_visible(true);
        }
    }

    fn proxy_wake_up(&mut self, event_loop: &dyn ActiveEventLoop) {
        if let (Some(runtime), Some(ctx), Some(engine)) = (
            self.quick_runtime.as_mut(),
            self.ctx.as_mut(),
            self.engine.as_mut(),
        ) && runtime.drain_events(ctx, engine, event_loop)
        {
            return;
        }
        #[cfg(target_os = "macos")]
        while self.ctx.is_some() && self.engine.is_some() {
            let Some(event) = native_menu::take_pending_event() else {
                break;
            };
            if let (Some(ctx), Some(engine)) = (self.ctx.as_mut(), self.engine.as_mut()) {
                let handled = panic::catch_unwind(AssertUnwindSafe(|| {
                    let dirty = match event {
                        NativeMenuEvent::Action(action) => ActionHandler::handle(
                            ctx,
                            engine,
                            event_loop,
                            self.conf_path.as_str(),
                            action,
                        ),
                        NativeMenuEvent::Step(kind, delta) => handlers::handle_menu_stepper(
                            ctx,
                            engine,
                            self.conf_path.as_str(),
                            kind,
                            delta,
                        ),
                    };
                    if dirty {
                        ctx.window.request_redraw();
                    }
                }));
                if handled.is_err() {
                    error!(?event, "deferred native menu event panicked");
                }
            }
        }
        #[cfg(target_os = "macos")]
        if matches!(self.mode, AppMode::Main) {
            while let Some(vm_event) = crate::linux_vm::client::take_pending_event() {
                if let (Some(ctx), Some(engine)) = (self.ctx.as_mut(), self.engine.as_mut()) {
                    use crate::linux_vm::{client::LinuxVmEvent, protocol::GuiControlRequest};
                    match vm_event {
                        LinuxVmEvent::Toast(msg) => {
                            engine.show_toast(ctx, msg, None);
                            ctx.window.request_redraw();
                        },
                        LinuxVmEvent::DockerFailed(err) => {
                            error!(error = %err, "Docker VM setup failed; disabling linux_machine.docker");
                            disable_docker_setting(ctx, engine, &self.conf_path);
                            if !engine.has_linux_tabs() {
                                let paths = crate::linux_vm::client::active_paths(
                                    ctx.config.linux_machine.resolved_storage_path(),
                                );
                                crate::linux_vm::client::spawn_shutdown_vm(
                                    paths,
                                    !ctx.config.linux_machine.persist_vm,
                                    false,
                                );
                            }
                            let summary = err.lines().next().unwrap_or(&err);
                            engine.show_toast(
                                ctx,
                                format!("Docker VM setup failed ({summary}) — Docker turned off"),
                                None,
                            );
                            ctx.window.request_redraw();
                        },
                        LinuxVmEvent::DisableDockerConfig => {
                            disable_docker_setting(ctx, engine, &self.conf_path);
                        },
                        LinuxVmEvent::RestartLinuxTabs { conf_path } => {
                            if engine.tab_restart_linux_tabs(ctx, &conf_path) {
                                ctx.window.request_redraw();
                            }
                        },
                        LinuxVmEvent::GuiControl(req) => {
                            let has_linux_tabs = engine.has_linux_tabs();
                            match req {
                                GuiControlRequest::RestartVm => {
                                    crate::linux_vm::client::spawn_restart_running_vm(
                                        self.conf_path.clone(),
                                        ctx.config.linux_machine.clone(),
                                        has_linux_tabs,
                                        ctx.event_loop_proxy.clone(),
                                    );
                                },
                                GuiControlRequest::RecreateVm => {
                                    crate::linux_vm::client::spawn_recreate_vm(
                                        self.conf_path.clone(),
                                        ctx.config.linux_machine.clone(),
                                        has_linux_tabs,
                                        ctx.event_loop_proxy.clone(),
                                    );
                                },
                                GuiControlRequest::DeleteDownloadedImages { storage_path } => {
                                    engine.tab_close_all_linux(ctx);
                                    disable_docker_setting(ctx, engine, &self.conf_path);
                                    let storage = storage_path
                                        .as_deref()
                                        .map(crate::manifest::expand_tilde)
                                        .unwrap_or_else(|| {
                                            ctx.config.linux_machine.resolved_storage_path()
                                        });
                                    crate::linux_vm::client::spawn_delete_all_images(
                                        storage,
                                        ctx.event_loop_proxy.clone(),
                                    );
                                    ctx.window.request_redraw();
                                },
                                GuiControlRequest::ReloadConfig => {
                                    let conf_path = self.conf_path.clone();
                                    if let Err(err) = ctx.reload_config(engine, &conf_path) {
                                        error!(
                                            error = %err,
                                            path = conf_path.as_str(),
                                            "failed to reload config after settings save notification"
                                        );
                                    } else {
                                        ctx.window.request_redraw();
                                    }
                                },
                            }
                        },
                    }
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
        if let (Some(runtime), Some(ctx), Some(engine)) = (
            self.quick_runtime.as_mut(),
            self.ctx.as_mut(),
            self.engine.as_mut(),
        ) && runtime.on_window_event(ctx, engine, event_loop, &event)
        {
            return;
        }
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
                    PhysicalPosition::new(pos[0] as f64, pos[1] as f64),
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
                let handled = panic::catch_unwind(AssertUnwindSafe(|| {
                    PointerButtonHandler::handle(
                        ctx,
                        engine,
                        event_loop,
                        self.conf_path.as_str(),
                        state,
                        button,
                        position,
                    );
                }));
                if handled.is_err() {
                    error!("pointer button handler panicked; keeping window alive");
                }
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
                if matches!(self.mode, AppMode::Quick) {
                    if let (Some(runtime), Some(ctx), Some(engine)) = (
                        self.quick_runtime.as_mut(),
                        self.ctx.as_mut(),
                        self.engine.as_mut(),
                    ) {
                        runtime.on_close_requested(ctx, engine);
                    }
                    return;
                }
                let ctx = self.ctx.as_mut().expect("context not initialized");
                let engine = self.engine.as_mut().expect("engine not initialized");
                CloseRequestedHandler::handle(ctx, engine, event_loop, self.conf_path.as_str());
            },
            WindowEvent::RedrawRequested => {
                let conf_path = self.conf_path.clone();
                let ctx = self.ctx.as_mut().expect("context not initialized");
                let engine = self.engine.as_mut().expect("engine not initialized");
                let mut config_reloaded = false;

                let had_settings_open = engine
                    .renderer
                    .chrome
                    .pipeline
                    .bindings
                    .tab_bar
                    .find_settings()
                    .is_some();

                use crate::gui::render::operators::PaneOperator;
                let closed_any = engine.close_exited_panes(ctx, event_loop);
                match runtime::empty_window_action(self.mode, closed_any, engine.tab_is_empty()) {
                    EmptyWindowAction::ExitMain => {
                        handlers::close_window(ctx, event_loop);
                        return;
                    },
                    EmptyWindowAction::ResetQuick => {
                        if let Some(runtime) = self.quick_runtime.as_mut() {
                            runtime.reset_after_last_shell(ctx, engine);
                        }
                        return;
                    },
                    EmptyWindowAction::None => {},
                }

                // Live-reload while the singleton settings tab is open, as well
                // as on the frame right after it exits cleanly (`q`/`Esc` after
                // saving) so saved changes like `linux_machine.docker` are never
                // missed.
                let settings_open = engine
                    .renderer
                    .chrome
                    .pipeline
                    .bindings
                    .tab_bar
                    .find_settings()
                    .is_some();
                if settings_open {
                    let mtime = fs::metadata(&conf_path).and_then(|m| m.modified()).ok();
                    match engine.settings_config_mtime {
                        None => {
                            // First sample records the baseline (even when the config file
                            // does not exist yet) so the very first save triggers reload.
                            engine.settings_config_mtime = Some(mtime);
                        },
                        Some(prev) if prev != mtime => {
                            engine.settings_config_mtime = Some(mtime);
                            if let Err(err) = ctx.reload_config(engine, &conf_path) {
                                error!(error = %err, path = conf_path.as_str(), "failed to reload config after settings save");
                            } else {
                                config_reloaded = true;
                            }
                        },
                        _ => {},
                    }
                } else {
                    if had_settings_open {
                        config_reloaded = engine.sync_config_if_modified(ctx, &conf_path);
                    }
                    engine.settings_config_mtime = None;
                }
                if config_reloaded && let Some(runtime) = self.quick_runtime.as_mut() {
                    runtime.on_config_reloaded(ctx, engine);
                }

                if engine.renderer.chrome.pipeline.bindings.tab_bar.is_empty() {
                    return;
                }

                let resize_pending = engine.process_pending_resizes();
                if resize_pending {
                    engine.schedule_redraw_at(Instant::now() + Duration::from_millis(16));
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
                let _ = event_loop.fetch_data_transfer(id, &TypeHint::UriList);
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
                debug!(?theme, "system theme changed");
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
        let now = Instant::now();
        let runtime_deadline = if let (Some(runtime), Some(ctx), Some(engine)) = (
            self.quick_runtime.as_mut(),
            self.ctx.as_mut(),
            self.engine.as_mut(),
        ) {
            runtime.on_about_to_wait(ctx, engine, event_loop, now)
        } else {
            None
        };
        if let Some(engine) = self.engine.as_mut()
            && engine
                .next_redraw_at
                .is_some_and(|deadline| now >= deadline)
        {
            engine.next_redraw_at = None;
            if let Some(ctx) = self.ctx.as_ref() {
                ctx.window.request_redraw();
            }
        }
        let engine_deadline = self
            .engine
            .as_ref()
            .and_then(|engine| engine.next_redraw_at);
        let next = match (engine_deadline, runtime_deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        match next {
            Some(deadline) => event_loop.set_control_flow(ControlFlow::WaitUntil(deadline)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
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
        quick_events: Option<QuickEventQueue>,
    ) -> Self {
        Self {
            ctx: None,
            engine: None,
            conf_path,
            mode,
            quick_events,
            quick_runtime: None,
            quick_watchdog: None,
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // Some termination paths (notably macOS `Cmd+Q`/Dock quit, which
        // bypasses `WindowEvent::CloseRequested`, and closing the last tab)
        // can tear down the handler before the background saver runs. Persist
        // one final snapshot covering every tab and pane synchronously.
        if let Some(engine) = self.engine.as_ref() {
            session::save_session(engine);
        }
        #[cfg(target_os = "macos")]
        if matches!(self.mode, AppMode::Main)
            && let Some(ctx) = self.ctx.as_ref()
        {
            crate::linux_vm::client::stop_gui_control_server();
            if !ctx.config.linux_machine.docker {
                let paths = crate::linux_vm::client::active_paths(
                    ctx.config.linux_machine.resolved_storage_path(),
                );
                crate::linux_vm::client::request_shutdown_on_window_close(
                    &paths,
                    !ctx.config.linux_machine.persist_vm,
                );
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn disable_docker_setting(ctx: &mut Context, engine: &mut Engine, conf_path: &str) {
    ctx.config.linux_machine.docker = false;
    let mut edits = std::collections::BTreeMap::new();
    edits.insert("linux_machine.docker".to_owned(), "false".to_owned());
    if let Err(save_err) = navix_settings::save_config(conf_path, &edits) {
        warn!(
            error = %save_err,
            "failed to disable linux_machine.docker in config"
        );
    } else {
        let mtime = fs::metadata(conf_path).and_then(|m| m.modified()).ok();
        engine.loaded_config_mtime = mtime;
        engine.settings_config_mtime = Some(mtime);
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
