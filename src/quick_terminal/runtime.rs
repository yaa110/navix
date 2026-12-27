use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use anyhow::Result;
use cursor_icon::CursorIcon;
use winit::{
    dpi::{LogicalPosition, LogicalSize, PhysicalPosition},
    event::{ButtonSource, ElementState, MouseButton, WindowEvent},
    event_loop::ActiveEventLoop,
};

use crate::{
    gui::{
        AppMode, Context, WindowProfile,
        render::{Engine, operators::TabOperator},
        session::{clear_quick_session_data, flush_session_saver},
    },
    manifest::{
        Config, KeyBinding, QuickTerminalPosition, QuickTerminalScreen, QuickTerminalTabPosition,
        TabPosition,
    },
    quick_terminal::{
        animation::{SLIDE_DURATION, SlideAnimation},
        events::{QuickEvent, QuickEventQueue},
        geometry::{
            NormalizedSize, QuickResizeHandle, RectF64, WidthEdge, anchor_rect, hit_test_resize,
            load_geometry, resize_geometry, save_geometry,
        },
        ipc::{self, IpcRequest},
        paths::QuickPaths,
        platform::{self, PlatformCapabilities},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmptyWindowAction {
    None,
    ExitMain,
    ResetQuick,
}

/// Decides what closing the last shell should do for the active window mode.
pub fn empty_window_action(mode: AppMode, closed_any: bool, is_empty: bool) -> EmptyWindowAction {
    if !closed_any || !is_empty {
        return EmptyWindowAction::None;
    }
    match mode {
        AppMode::Main => EmptyWindowAction::ExitMain,
        AppMode::Quick => EmptyWindowAction::ResetQuick,
    }
}

const FOCUS_GUARD: Duration = Duration::from_millis(250);
const ANIMATION_FRAME: Duration = Duration::from_millis(16);
const RESIZE_EDGE_ZONE: f64 = 8.0;
const RESIZE_APPLY_INTERVAL: Duration = Duration::from_millis(8);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeSettings {
    pub enabled: bool,
    pub shortcut: KeyBinding,
    pub position: QuickTerminalPosition,
    pub tab_position: QuickTerminalTabPosition,
    pub screen: QuickTerminalScreen,
    pub animation: bool,
    pub hide_on_focus_loss: bool,
}

impl RuntimeSettings {
    pub fn from_config(config: &Config) -> Self {
        let quick = &config.quick_terminal;
        Self {
            enabled: quick.enabled,
            shortcut: quick.shortcut.clone(),
            position: quick.position,
            tab_position: quick.tab_position,
            screen: quick.screen,
            animation: quick.animation,
            hide_on_focus_loss: quick.hide_on_focus_loss,
        }
    }
}

impl Default for RuntimeSettings {
    fn default() -> Self {
        Self::from_config(&Config::default())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VisibilityState {
    Hidden,
    Showing,
    Visible,
    Hiding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HideReason {
    User,
    FocusLoss,
    Reset,
    CloseRequested,
}

/// Pure visibility/animation/focus state machine for Quick Terminal.
#[derive(Clone, Debug)]
pub struct VisibilityModel {
    pub state: VisibilityState,
    pub target_rect: RectF64,
    pub offscreen_y: f64,
    pub animation: Option<SlideAnimation>,
    pub animation_enabled: bool,
    pub focus_guard_until: Option<Instant>,
    pub pending_focus_loss: bool,
    pub hide_reason: Option<HideReason>,
    pub settings: RuntimeSettings,
}

impl Default for VisibilityModel {
    fn default() -> Self {
        Self::new()
    }
}

impl VisibilityModel {
    pub fn new() -> Self {
        let settings = RuntimeSettings::default();
        Self {
            state: VisibilityState::Hidden,
            target_rect: RectF64 {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            offscreen_y: 0.0,
            animation: None,
            animation_enabled: settings.animation,
            focus_guard_until: None,
            pending_focus_loss: false,
            hide_reason: None,
            settings,
        }
    }

    pub fn apply_config(&mut self, config: &Config) -> bool {
        self.settings = RuntimeSettings::from_config(config);
        self.animation_enabled = self.settings.animation;
        if !self.settings.hide_on_focus_loss {
            self.pending_focus_loss = false;
        }
        !self.settings.enabled
    }

    pub fn begin_show(
        &mut self,
        now: Instant,
        work: RectF64,
        geometry: NormalizedSize,
        anchor: QuickTerminalPosition,
        min_size: (f64, f64),
        animate: bool,
    ) -> RectF64 {
        if matches!(
            self.state,
            VisibilityState::Showing | VisibilityState::Visible
        ) {
            return self.target_rect;
        }
        let target_rect = anchor_rect(work, geometry, anchor, min_size);
        let offscreen_y = match anchor {
            QuickTerminalPosition::Top => work.y - target_rect.height,
            QuickTerminalPosition::Bottom => work.y + work.height,
        };
        let target_y = target_rect.y;
        let animate = animate && self.animation_enabled;
        self.target_rect = target_rect;
        self.offscreen_y = offscreen_y;
        self.focus_guard_until = Some(now + FOCUS_GUARD);
        self.pending_focus_loss = false;
        self.hide_reason = None;

        if self.state == VisibilityState::Hiding
            && animate
            && let Some(current) = self.animation
        {
            let current_y = current.sample(now);
            self.animation = Some(SlideAnimation::new(current_y, target_y, now));
            self.state = VisibilityState::Showing;
        } else if animate {
            self.animation = Some(SlideAnimation::new(offscreen_y, target_y, now));
            self.state = VisibilityState::Showing;
        } else {
            self.animation = None;
            self.state = VisibilityState::Visible;
        }
        target_rect
    }

    pub fn begin_hide(&mut self, now: Instant, animate: bool) {
        self.begin_hide_with_reason(now, animate, HideReason::User);
    }

    pub fn begin_hide_with_reason(&mut self, now: Instant, animate: bool, reason: HideReason) {
        if matches!(
            self.state,
            VisibilityState::Hidden | VisibilityState::Hiding
        ) {
            return;
        }
        self.pending_focus_loss = false;
        self.hide_reason = Some(reason);
        if animate && self.animation_enabled {
            let current_y = self.current_y(now);
            self.animation = Some(SlideAnimation::new(current_y, self.offscreen_y, now));
            self.state = VisibilityState::Hiding;
        } else {
            self.animation = None;
            self.state = VisibilityState::Hidden;
        }
    }

    pub fn take_hide_reason(&mut self) -> Option<HideReason> {
        self.hide_reason.take()
    }

    pub fn toggle(
        &mut self,
        now: Instant,
        work: RectF64,
        geometry: NormalizedSize,
        anchor: QuickTerminalPosition,
        min_size: (f64, f64),
        animate: bool,
    ) -> VisibilityState {
        match self.state {
            VisibilityState::Hidden | VisibilityState::Hiding => {
                self.begin_show(now, work, geometry, anchor, min_size, animate);
            },
            VisibilityState::Showing | VisibilityState::Visible => {
                self.begin_hide(now, animate);
            },
        }
        self.state
    }

    pub fn current_y(&self, now: Instant) -> f64 {
        self.animation
            .map(|animation| animation.sample(now))
            .unwrap_or(self.target_rect.y)
    }

    /// Advances an active animation or deferred focus-loss transition.
    /// Returns true when the state changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        if self.state == VisibilityState::Visible
            && self.pending_focus_loss
            && self.settings.hide_on_focus_loss
            && self.focus_guard_until.is_none_or(|until| now >= until)
        {
            self.begin_hide_with_reason(now, self.animation_enabled, HideReason::FocusLoss);
            return true;
        }
        let mut changed = false;
        if let Some(animation) = self.animation {
            if animation.is_done(now) {
                let next = match self.state {
                    VisibilityState::Showing => VisibilityState::Visible,
                    VisibilityState::Hiding => VisibilityState::Hidden,
                    other => other,
                };
                self.animation = None;
                if next != self.state {
                    self.state = next;
                    changed = true;
                }
            }
        } else if self.state == VisibilityState::Showing {
            self.state = VisibilityState::Visible;
            changed = true;
        } else if self.state == VisibilityState::Hiding {
            self.state = VisibilityState::Hidden;
            changed = true;
        }
        if self.state == VisibilityState::Visible
            && self.pending_focus_loss
            && self.settings.hide_on_focus_loss
            && self.focus_guard_until.is_none_or(|until| now >= until)
        {
            self.begin_hide_with_reason(now, self.animation_enabled, HideReason::FocusLoss);
            changed = true;
        }
        changed
    }

    pub fn on_focus_lost(&mut self, now: Instant) -> bool {
        if !self.settings.hide_on_focus_loss {
            self.pending_focus_loss = false;
            return false;
        }
        match self.state {
            VisibilityState::Hidden | VisibilityState::Hiding => false,
            VisibilityState::Showing => {
                self.pending_focus_loss = true;
                false
            },
            VisibilityState::Visible => {
                if self.focus_guard_until.is_some_and(|until| now < until) {
                    self.pending_focus_loss = true;
                    return false;
                }
                self.pending_focus_loss = false;
                self.begin_hide_with_reason(now, self.animation_enabled, HideReason::FocusLoss);
                true
            },
        }
    }

    pub fn on_focus_gained(&mut self) {
        self.pending_focus_loss = false;
        self.focus_guard_until = None;
    }

    pub fn should_restore_focus(&self, reason: Option<HideReason>) -> bool {
        !matches!(reason, Some(HideReason::FocusLoss))
    }

    pub fn animation_deadline(&self) -> Option<Instant> {
        self.animation
            .map(|animation| animation.started_at + animation.duration)
    }
}

/// Live resize session used for both testing and window integration.
pub struct ResizeSession {
    path: PathBuf,
    handle: QuickResizeHandle,
    start: NormalizedSize,
    work: RectF64,
    anchor: QuickTerminalPosition,
    min_size: (f64, f64),
    start_pointer: (f64, f64),
}

impl ResizeSession {
    pub fn new(
        path: PathBuf,
        handle: QuickResizeHandle,
        start: NormalizedSize,
        work: RectF64,
        anchor: QuickTerminalPosition,
        min_size: (f64, f64),
        start_pointer: (f64, f64),
    ) -> Self {
        Self {
            path,
            handle,
            start,
            work,
            anchor,
            min_size,
            start_pointer,
        }
    }

    pub fn update(&mut self, pointer: (f64, f64)) -> (NormalizedSize, RectF64) {
        let delta = (
            pointer.0 - self.start_pointer.0,
            pointer.1 - self.start_pointer.1,
        );
        resize_geometry(
            self.work,
            self.start,
            self.anchor,
            self.handle,
            delta,
            self.min_size,
        )
    }

    pub fn finish(&mut self, geometry: NormalizedSize) -> std::io::Result<()> {
        save_geometry(&self.path, geometry)
    }
}

struct ResizeDrag {
    session: ResizeSession,
    last_apply: Instant,
}

pub struct QuickRuntime {
    paths: QuickPaths,
    events: QuickEventQueue,
    conf_path: String,
    model: VisibilityModel,
    geometry: NormalizedSize,
    settings: RuntimeSettings,
    caps: PlatformCapabilities,
    saved_focus: Option<platform::FocusToken>,
    work_area: Option<RectF64>,
    resize: Option<ResizeDrag>,
    last_pointer_logical: Option<(f64, f64)>,
    hotkey: Option<platform::HotkeyRegistration>,
    hotkey_shortcut: Option<KeyBinding>,
    next_config_poll: Instant,
    config_mtime: Option<Option<SystemTime>>,
}

impl QuickRuntime {
    pub fn new(
        ctx: &Context,
        _engine: &mut Engine,
        paths: QuickPaths,
        events: QuickEventQueue,
        conf_path: String,
    ) -> Result<Self> {
        let geometry = load_geometry(&paths.geometry);
        let config_mtime = Some(read_config_mtime(&conf_path));
        let caps = platform::capabilities();
        if let Some(warning) = &caps.warning {
            tracing::warn!("{warning}");
            events.set_hotkey_error(Some(warning.clone()));
        }
        let settings = RuntimeSettings::from_config(&ctx.config);
        let mut model = VisibilityModel::new();
        let _disabled = model.apply_config(&ctx.config);
        model.animation_enabled = settings.animation && caps.supports_animation;
        let mut runtime = Self {
            paths,
            events,
            conf_path,
            model,
            geometry,
            settings,
            caps,
            saved_focus: None,
            work_area: None,
            resize: None,
            last_pointer_logical: None,
            hotkey: None,
            hotkey_shortcut: None,
            next_config_poll: Instant::now() + Duration::from_millis(250),
            config_mtime,
        };
        runtime.sync_hotkey(ctx);
        Ok(runtime)
    }

    fn sync_hotkey(&mut self, ctx: &Context) {
        let shortcut = ctx.config.quick_terminal.shortcut.clone();
        if matches!(shortcut.key, winit::keyboard::KeyCode::Unidentified)
            || !self.caps.supports_global_shortcut
        {
            self.hotkey = None;
            self.hotkey_shortcut = None;
            if self.caps.supports_global_shortcut {
                self.events.set_hotkey_error(None);
            }
            return;
        }
        if self.hotkey.is_some() && self.hotkey_shortcut.as_ref() == Some(&shortcut) {
            return;
        }
        self.hotkey = None;
        self.hotkey_shortcut = None;
        match platform::register_hotkey(shortcut.clone(), Arc::new(self.events.clone())) {
            Ok(registration) => {
                self.hotkey = Some(registration);
                self.hotkey_shortcut = Some(shortcut);
                self.events.set_hotkey_error(None);
            },
            Err(err) => {
                tracing::warn!(error = %err, "failed to register quick terminal global shortcut");
                self.events.set_hotkey_error(Some(err.to_string()));
            },
        }
    }

    pub fn drain_events(
        &mut self,
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
    ) -> bool {
        let events = self.events.drain();
        for event in events {
            match event {
                QuickEvent::Show => self.show(ctx, engine, Instant::now()),
                QuickEvent::Hide => self.hide(ctx, Instant::now()),
                QuickEvent::Toggle => self.toggle(ctx, engine, Instant::now()),
                QuickEvent::ReloadConfig => {
                    let conf_path = self.conf_path.clone();
                    match ctx.reload_config(engine, &conf_path) {
                        Ok(_) => self.on_config_reloaded(ctx, engine),
                        Err(err) => {
                            tracing::warn!(error = %err, path = conf_path.as_str(), "failed to reload quick terminal config");
                        },
                    }
                },
                QuickEvent::ResetAndHide => self.reset_after_last_shell(ctx, engine),
                QuickEvent::Shutdown | QuickEvent::ShutdownAndClean => {
                    event_loop.exit();
                    return true;
                },
            }
        }
        false
    }

    pub fn on_config_reloaded(&mut self, ctx: &Context, _engine: &mut Engine) {
        self.config_mtime = Some(read_config_mtime(&self.conf_path));
        let disabled = self.model.apply_config(&ctx.config);
        self.settings = RuntimeSettings::from_config(&ctx.config);
        self.caps = platform::capabilities();
        self.model.animation_enabled = self.settings.animation && self.caps.supports_animation;
        if let Some(warning) = &self.caps.warning {
            tracing::warn!("{warning}");
        }
        self.sync_hotkey(ctx);
        if disabled {
            self.request_self_cleanup();
            return;
        }
        if matches!(
            self.model.state,
            VisibilityState::Visible | VisibilityState::Showing
        ) {
            let work = self.resolve_work_area(ctx);
            let rect = anchor_rect(
                work,
                self.geometry,
                self.settings.position,
                self.min_size(ctx),
            );
            self.work_area = Some(work);
            self.model.target_rect = rect;
            self.model.offscreen_y = match self.settings.position {
                QuickTerminalPosition::Top => work.y - rect.height,
                QuickTerminalPosition::Bottom => work.y + work.height,
            };
            self.apply_live_rect(ctx, rect);
            ctx.window.request_redraw();
        }
    }

    pub fn apply_tab_position(&mut self, ctx: &mut Context) {
        ctx.profile = WindowProfile::for_mode(AppMode::Quick, &ctx.config);
        ctx.config.tab.position = ctx.profile.tab_bar_position;
    }

    fn request_self_cleanup(&self) {
        let sent = ipc::send_request(
            &self.paths.socket,
            &IpcRequest::ShutdownAndClean,
            Duration::from_millis(500),
        )
        .is_ok();
        if !sent {
            self.events.request_cleanup();
            self.events.push(QuickEvent::ShutdownAndClean);
        }
    }

    pub fn show(&mut self, ctx: &mut Context, engine: &mut Engine, now: Instant) {
        if matches!(
            self.model.state,
            VisibilityState::Showing | VisibilityState::Visible
        ) {
            return;
        }
        let work = self.resolve_work_area(ctx);
        let min = self.min_size(ctx);
        let animate =
            self.settings.animation && self.caps.supports_anchor && self.caps.supports_animation;
        if self.saved_focus.is_none() {
            self.saved_focus = platform::save_focus();
        }
        let rect = self.model.begin_show(
            now,
            work,
            self.geometry,
            self.settings.position,
            min,
            animate,
        );
        self.work_area = Some(work);
        let _ = ctx
            .window
            .request_surface_size(LogicalSize::new(rect.width, rect.height).into());
        let y = self.model.current_y(now);
        ctx.window
            .set_outer_position(LogicalPosition::new(rect.x, y).into());
        ctx.window.set_visible(true);
        ctx.window.focus_window();
        self.events.set_visible(true);
        if engine.tab_is_empty() {
            engine.tab_create(ctx, None, env!("CARGO_PKG_NAME"), TabPosition::First);
        }
        ctx.window.request_redraw();
    }

    pub fn hide(&mut self, ctx: &mut Context, now: Instant) {
        if matches!(self.model.state, VisibilityState::Hidden) {
            return;
        }
        self.persist_geometry();
        let animate =
            self.settings.animation && self.caps.supports_anchor && self.caps.supports_animation;
        self.model.begin_hide(now, animate);
        if self.model.state == VisibilityState::Hidden {
            self.finish_hidden(ctx);
        } else {
            ctx.window.request_redraw();
        }
    }

    pub fn toggle(&mut self, ctx: &mut Context, engine: &mut Engine, now: Instant) {
        match self.model.state {
            VisibilityState::Hidden | VisibilityState::Hiding => self.show(ctx, engine, now),
            VisibilityState::Showing | VisibilityState::Visible => self.hide(ctx, now),
        }
    }

    fn finish_hidden(&mut self, ctx: &Context) {
        self.persist_geometry();
        ctx.window.set_visible(false);
        self.events.set_visible(false);
        let reason = self.model.take_hide_reason();
        let token = self.saved_focus.take();
        if self.model.should_restore_focus(reason)
            && let Some(token) = token
        {
            platform::restore_focus(token);
        }
        self.model.pending_focus_loss = false;
    }

    fn persist_geometry(&self) {
        if let Err(err) = save_geometry(&self.paths.geometry, self.geometry) {
            tracing::warn!(error = %err, path = %self.paths.geometry.display(), "failed to persist quick terminal geometry");
        }
    }

    /// Clears Quick layout/history/Kitty data, hides the window, restores
    /// focus, and keeps both geometry and the helper process alive.
    pub fn reset_after_last_shell(&mut self, ctx: &mut Context, _engine: &mut Engine) {
        let _ = flush_session_saver(Duration::from_secs(1));
        if let Err(err) = clear_quick_session_data(&self.paths) {
            tracing::warn!(error = %err, "failed to clear quick terminal session data");
        }
        self.persist_geometry();
        self.model.animation = None;
        self.model.state = VisibilityState::Hidden;
        self.model.focus_guard_until = None;
        self.model.pending_focus_loss = false;
        self.model.hide_reason = Some(HideReason::Reset);
        self.resize = None;
        self.events.set_visible(false);
        ctx.window.set_visible(false);
        if let Some(token) = self.saved_focus.take() {
            platform::restore_focus(token);
        }
    }

    /// Handles an OS close request for the Quick helper without exiting it.
    pub fn on_close_requested(&mut self, ctx: &mut Context, _engine: &mut Engine) {
        self.persist_geometry();
        self.model.animation = None;
        self.model.state = VisibilityState::Hidden;
        self.model.focus_guard_until = None;
        self.model.pending_focus_loss = false;
        self.model.hide_reason = Some(HideReason::CloseRequested);
        self.resize = None;
        self.events.set_visible(false);
        ctx.window.set_visible(false);
        if let Some(token) = self.saved_focus.take() {
            platform::restore_focus(token);
        }
    }

    pub fn on_focus_changed(&mut self, ctx: &Context, focused: bool, now: Instant) {
        if focused {
            self.model.on_focus_gained();
            return;
        }
        // A focus loss must end any in-progress resize: the pointer release can
        // be delivered to another window/app and would otherwise leave resize
        // capture stuck, suppressing future auto-hide transitions.
        self.resize = None;
        if self.model.on_focus_lost(now) {
            if self.model.state == VisibilityState::Hidden {
                // With animations disabled `on_focus_lost` transitions
                // directly to Hidden, so run the hide completion now instead
                // of waiting for an animation tick that will never occur.
                self.finish_hidden(ctx);
            } else {
                ctx.window.request_redraw();
            }
        }
    }

    pub fn on_about_to_wait(
        &mut self,
        ctx: &mut Context,
        engine: &mut Engine,
        _event_loop: &dyn ActiveEventLoop,
        now: Instant,
    ) -> Option<Instant> {
        let poll_deadline = self.poll_config(ctx, engine, now);
        let had_animation = self.model.animation.is_some()
            || matches!(
                self.model.state,
                VisibilityState::Showing | VisibilityState::Hiding
            );
        if had_animation {
            let y = self.model.current_y(now);
            ctx.window
                .set_outer_position(LogicalPosition::new(self.model.target_rect.x, y).into());
        }
        let transitioned = self.model.tick(now);
        match self.model.state {
            VisibilityState::Hidden if had_animation || transitioned => {
                self.finish_hidden(ctx);
            },
            VisibilityState::Visible if had_animation => {
                ctx.window.set_outer_position(
                    LogicalPosition::new(self.model.target_rect.x, self.model.target_rect.y).into(),
                );
                ctx.window.request_redraw();
            },
            _ => {},
        }
        let mut next = poll_deadline;
        if matches!(
            self.model.state,
            VisibilityState::Showing | VisibilityState::Hiding
        ) {
            ctx.window.request_redraw();
            let end = self
                .model
                .animation_deadline()
                .unwrap_or(now + SLIDE_DURATION);
            let deadline = (now + ANIMATION_FRAME).min(end);
            next = Some(next.map_or(deadline, |current| current.min(deadline)));
        } else if self.model.state == VisibilityState::Visible && self.model.pending_focus_loss {
            let deadline = self
                .model
                .focus_guard_until
                .unwrap_or(now + Duration::from_millis(16));
            next = Some(next.map_or(deadline, |current| current.min(deadline)));
        }
        next
    }

    fn poll_config(
        &mut self,
        ctx: &mut Context,
        engine: &mut Engine,
        now: Instant,
    ) -> Option<Instant> {
        if now < self.next_config_poll {
            return Some(self.next_config_poll);
        }
        self.next_config_poll = now + Duration::from_millis(250);
        let mtime = read_config_mtime(&self.conf_path);
        if self.config_mtime.as_ref() != Some(&mtime) {
            self.config_mtime = Some(mtime);
            let conf_path = self.conf_path.clone();
            match ctx.reload_config(engine, &conf_path) {
                Ok(_) => self.on_config_reloaded(ctx, engine),
                Err(err) => {
                    tracing::warn!(error = %err, path = conf_path.as_str(), "failed to reload quick terminal config");
                },
            }
        }
        Some(self.next_config_poll)
    }

    pub fn on_window_event(
        &mut self,
        ctx: &mut Context,
        engine: &mut Engine,
        _event_loop: &dyn ActiveEventLoop,
        event: &WindowEvent,
    ) -> bool {
        match event {
            WindowEvent::Focused(focused) => {
                self.on_focus_changed(ctx, *focused, Instant::now());
                false
            },
            WindowEvent::ScaleFactorChanged { .. } => {
                if matches!(
                    self.model.state,
                    VisibilityState::Visible | VisibilityState::Showing
                ) {
                    let work = self.resolve_work_area(ctx);
                    let rect = anchor_rect(
                        work,
                        self.geometry,
                        self.settings.position,
                        self.min_size(ctx),
                    );
                    self.work_area = Some(work);
                    self.model.target_rect = rect;
                    self.apply_live_rect(ctx, rect);
                    ctx.window.request_redraw();
                }
                false
            },
            WindowEvent::PointerMoved { position, .. } => {
                let scale = ctx.window.scale_factor().max(1.0);
                let logical = (position.x / scale, position.y / scale);
                let absolute = absolute_pointer_for_window(ctx, position, scale);
                self.last_pointer_logical = Some(logical);
                if self.resize.is_some() {
                    let Some(drag) = self.resize.as_mut() else {
                        return false;
                    };
                    let (size, rect) = drag.session.update(absolute);
                    self.geometry = size;
                    self.model.target_rect = rect;
                    if let Some(work) = self.work_area {
                        self.model.offscreen_y = match self.settings.position {
                            QuickTerminalPosition::Top => work.y - rect.height,
                            QuickTerminalPosition::Bottom => work.y + work.height,
                        };
                    }
                    if drag.last_apply.elapsed() >= RESIZE_APPLY_INTERVAL {
                        drag.last_apply = Instant::now();
                        self.apply_live_rect(ctx, rect);
                        ctx.window.request_redraw();
                    }
                    return true;
                }
                if self.model.state == VisibilityState::Visible
                    && let Some(handle) = self.hit_test(ctx, logical)
                {
                    engine.set_cursor_icon(ctx, resize_cursor(handle));
                    return true;
                }
                false
            },
            WindowEvent::PointerButton {
                state,
                button: ButtonSource::Mouse(MouseButton::Left),
                position,
                ..
            } => {
                let scale = ctx.window.scale_factor().max(1.0);
                let logical = (position.x / scale, position.y / scale);
                let absolute = absolute_pointer_for_window(ctx, position, scale);
                match state {
                    ElementState::Pressed => {
                        if self.resize.is_some() {
                            return true;
                        }
                        if self.model.state != VisibilityState::Visible {
                            return false;
                        }
                        let Some(handle) = self.hit_test(ctx, logical) else {
                            return false;
                        };
                        let work = self.resolve_work_area(ctx);
                        let session = ResizeSession::new(
                            self.paths.geometry.clone(),
                            handle,
                            self.geometry,
                            work,
                            self.settings.position,
                            self.min_size(ctx),
                            absolute,
                        );
                        self.resize = Some(ResizeDrag {
                            session,
                            last_apply: Instant::now(),
                        });
                        self.work_area = Some(work);
                        engine.set_cursor_icon(ctx, resize_cursor(handle));
                        true
                    },
                    ElementState::Released => {
                        if let Some(mut drag) = self.resize.take() {
                            self.apply_live_rect(ctx, self.model.target_rect);
                            if let Err(err) = drag.session.finish(self.geometry) {
                                tracing::warn!(error = %err, "failed to save quick terminal geometry");
                            }
                            engine.set_cursor_icon(ctx, CursorIcon::Default);
                            return true;
                        }
                        false
                    },
                }
            },
            _ => false,
        }
    }

    fn hit_test(&self, ctx: &Context, local: (f64, f64)) -> Option<QuickResizeHandle> {
        let width = self.model.target_rect.width;
        let height = self.model.target_rect.height;
        hit_test_resize(
            local.0,
            local.1,
            width,
            height,
            self.settings.position,
            RESIZE_EDGE_ZONE,
        )
        .filter(|_| width > 0.0 && height > 0.0 && ctx.screen.width > 0)
    }

    fn apply_live_rect(&self, ctx: &Context, rect: RectF64) {
        let _ = ctx
            .window
            .request_surface_size(LogicalSize::new(rect.width, rect.height).into());
        ctx.window
            .set_outer_position(LogicalPosition::new(rect.x, rect.y).into());
    }

    fn min_size(&self, ctx: &Context) -> (f64, f64) {
        let padding = f64::from(ctx.config.pane.padding);
        let glyph_w = f64::from(ctx.glyph_size.0.max(1.0));
        let glyph_h = f64::from(ctx.glyph_size.1.max(1.0));
        (
            30.0 * glyph_w + 2.0 * padding,
            4.0 * glyph_h + 2.0 * padding,
        )
    }

    fn resolve_work_area(&self, ctx: &Context) -> RectF64 {
        if self.caps.supports_anchor
            && let Some(work) = platform::display_work_area(
                self.settings.screen,
                platform::pointer_location(),
                ctx.window.scale_factor().max(1.0),
            )
        {
            return work;
        }
        fallback_work_area(ctx)
    }
}

impl Drop for QuickRuntime {
    fn drop(&mut self) {
        self.persist_geometry();
    }
}

/// Converts a window-relative physical pointer position into absolute logical
/// screen coordinates using the window's current outer position.
pub fn absolute_pointer_logical(
    window_origin: (f64, f64),
    local_physical: (f64, f64),
    scale_factor: f64,
) -> (f64, f64) {
    let scale = scale_factor.max(1.0);
    (
        (window_origin.0 + local_physical.0) / scale,
        (window_origin.1 + local_physical.1) / scale,
    )
}

fn absolute_pointer_for_window(
    ctx: &Context,
    position: &PhysicalPosition<f64>,
    scale: f64,
) -> (f64, f64) {
    let origin = ctx
        .window
        .outer_position()
        .map(|pos| (f64::from(pos.x), f64::from(pos.y)))
        .unwrap_or((0.0, 0.0));
    absolute_pointer_logical(origin, (position.x, position.y), scale)
}

fn read_config_mtime(path: &str) -> Option<SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

fn fallback_work_area(ctx: &Context) -> RectF64 {
    let scale = ctx.window.scale_factor().max(1.0);
    if let Some(monitor) = ctx.window.current_monitor() {
        let position = monitor.position().unwrap_or(PhysicalPosition::new(0, 0));
        if let Some(size) = monitor.current_video_mode().map(|mode| mode.size()) {
            let width = f64::from(size.width) / scale;
            let height = f64::from(size.height) / scale;
            if width > 0.0 && height > 0.0 {
                return RectF64 {
                    x: f64::from(position.x) / scale,
                    y: f64::from(position.y) / scale,
                    width,
                    height,
                };
            }
        }
    }
    let scale = ctx.screen.scale_factor.max(1.0) as f64;
    RectF64 {
        x: 0.0,
        y: 0.0,
        width: f64::from(ctx.screen.width) / scale,
        height: f64::from(ctx.screen.height) / scale,
    }
}

fn resize_cursor(handle: QuickResizeHandle) -> CursorIcon {
    match (handle.width_edge, handle.height) {
        (Some(WidthEdge::Left), true) | (Some(WidthEdge::Right), true) => CursorIcon::NwseResize,
        (Some(_), false) => CursorIcon::EwResize,
        (None, true) => CursorIcon::NsResize,
        (None, false) => CursorIcon::Default,
    }
}
