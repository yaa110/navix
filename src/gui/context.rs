#[cfg(target_os = "macos")]
use std::cell::Cell;
use std::sync::Arc;

use anyhow::Result;
use cosmic_text::FontSystem;
use navix_pty::EventLoopConfig;
#[cfg(target_os = "macos")]
use objc2::{
    AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObject},
    sel,
};
#[cfg(target_os = "macos")]
use objc2_app_kit::{
    NSApplication, NSButton, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSViewFrameDidChangeNotification, NSWindow, NSWindowButton, NSWindowDidBecomeKeyNotification,
    NSWindowDidBecomeMainNotification, NSWindowDidDeminiaturizeNotification,
    NSWindowDidExitFullScreenNotification, NSWindowDidResizeNotification, NSWindowStyleMask,
};
#[cfg(target_os = "macos")]
use objc2_foundation::{
    MainThreadMarker, NSNotification, NSNotificationCenter, NSPoint, NSRect, NSSize,
};
use tracing::{error, warn};
#[cfg(target_os = "macos")]
use winit::dpi::LogicalPosition;
#[cfg(target_os = "macos")]
use winit::dpi::LogicalSize;
#[cfg(target_os = "linux")]
use winit::icon::Icon;
#[cfg(target_os = "linux")]
use winit::icon::RgbaIcon;
#[cfg(target_os = "macos")]
use winit::platform::macos::WindowAttributesMacOS;
use winit::{
    event_loop::{ActiveEventLoop, EventLoopProxy},
    keyboard::ModifiersState,
    window::{Theme as WindowTheme, Window, WindowAttributes, WindowButtons, WindowLevel},
};

use crate::{
    color::Color,
    gui::{
        AppMode, WindowProfile, render,
        render::{Engine, ToastAction},
        uniforms::has_dark_primary_text,
    },
    manifest::{Config, Decorations, FontFamily, Spec, Theme as ColorTheme},
    quick_terminal::{controller, events::QuickEventQueue},
    term::{
        KeyboardEncoder,
        pty::{Shell, ThreadPool},
        vte::state,
    },
};
#[cfg(target_os = "macos")]
use crate::{
    gui::uniforms::{SIDEBAR_WIDTH, TOOLBAR_HEIGHT},
    manifest::TabBarPosition,
};

/// Shared state for the GUI and renderer.
pub struct Context {
    pub mode: AppMode,
    pub profile: WindowProfile,
    /// Runtime-only user preference for tab-bar visibility; never persisted.
    pub tab_bar_user_visible: bool,
    pub quick_events: Option<QuickEventQueue>,
    pub config: Config,
    /// Dropped BEFORE `window` so all PTY worker threads (which hold an
    /// `Arc<Box<dyn Window>>` clone) join while the main thread still owns a
    /// strong reference to `window`. Otherwise the last `NSWindow` ref drops
    /// on a worker thread and deadlocks AppKit during shutdown.
    pub pty_pool: Arc<ThreadPool>,
    pub event_loop_proxy: EventLoopProxy,
    #[cfg(target_os = "macos")]
    mac_titlebar_buttons: Option<Retained<MacTitlebarButtons>>,
    pub window: Arc<Box<dyn Window>>,
    pub screen: Screen,
    /// Whether the OS currently reports a dark theme. Used only to resolve
    /// the `Inherit` theme; UI colors derive from the selected theme.
    pub os_dark: bool,
    /// Active resolved theme used by every renderer and widget.
    pub theme: ColorTheme,
    pub key_modifiers: ModifiersState,
    pub shell: Arc<Shell>,
    pub keyboard_encoder: KeyboardEncoder,
    /// Current font size in logical pixels (may differ from config on zoom).
    pub font_size: f32,
    /// Monospace glyph dimensions `(width, height)` in logical pixels.
    pub glyph_size: (f32, f32),
}

/// Physical screen dimensions and scale factor.
pub struct Screen {
    pub scale_factor: f32,
    pub width: u32,
    pub height: u32,
}

#[cfg(target_os = "macos")]
struct MacTitlebarButtonsIvars {
    window: Retained<NSWindow>,
    ui_scale: Cell<f64>,
    tab_position: Cell<TabBarPosition>,
    natural_center_x: Cell<f64>,
    natural_center_y: Cell<f64>,
    native_container_height: Cell<f64>,
    repositioning: Cell<bool>,
}

#[cfg(target_os = "macos")]
define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = MacTitlebarButtonsIvars]
    struct MacTitlebarButtons;

    impl MacTitlebarButtons {
        #[unsafe(method(layoutChanged:))]
        fn layout_changed(&self, _notification: &NSNotification) {
            self.reposition();
        }
    }
);

/// AppKit frame `(x, y, width, height)` for the native titlebar container that
/// keeps the traffic-light cluster aligned with the GPU control-button origin
/// for the active tab-bar position.
#[cfg(target_os = "macos")]
#[allow(clippy::too_many_arguments)]
fn titlebar_container_frame(
    window_width: f64,
    window_height: f64,
    ui_scale: f64,
    backing_scale: f64,
    position: TabBarPosition,
    natural_center_x: f64,
    natural_center_y: f64,
    native_height: f64,
) -> (f64, f64, f64, f64) {
    let center_offset = Context::macos_titlebar_center_from_top(ui_scale);
    let toolbar_height = f64::from(TOOLBAR_HEIGHT) * ui_scale;
    let sidebar_width = f64::from(SIDEBAR_WIDTH) * ui_scale;
    // Origin of the active toolbar/header region in AppKit bottom-left coords.
    let (origin_x, origin_y) = match position {
        TabBarPosition::Top | TabBarPosition::Left => (0.0, window_height - toolbar_height),
        TabBarPosition::Bottom => (0.0, 0.0),
        TabBarPosition::Right => (window_width - sidebar_width, window_height - toolbar_height),
    };
    let snap = |value: f64| {
        if backing_scale > 0.0 {
            (value * backing_scale).round() / backing_scale
        } else {
            value
        }
    };
    let x = snap((origin_x + center_offset - natural_center_x).max(0.0));
    let y = snap(origin_y + center_offset - natural_center_y);
    // Keep AppKit's native titlebar container height and full width so the
    // standard traffic-light cells keep their native rendering quality; only
    // translate the container to the active tab-bar corner.
    (x, y, window_width, native_height)
}

/// Returns the AppKit tracking rectangle covering the whole traffic-light
/// cluster (including gaps between circular buttons), matching the area
/// AppKit uses to reveal all control glyphs together.
#[cfg(target_os = "macos")]
fn titlebar_cluster_tracking_rect(first: NSRect, last: NSRect) -> NSRect {
    let min_x = first.origin.x.min(last.origin.x);
    let max_x = (first.origin.x + first.size.width).max(last.origin.x + last.size.width);
    let min_y = first.origin.y.min(last.origin.y);
    let max_y = (first.origin.y + first.size.height).max(last.origin.y + last.size.height);
    NSRect::new(
        NSPoint::new(min_x, min_y),
        NSSize::new((max_x - min_x).max(0.0), (max_y - min_y).max(0.0)),
    )
}

#[cfg(target_os = "macos")]
fn rect_approx_eq(lhs: NSRect, rhs: NSRect) -> bool {
    (lhs.origin.x - rhs.origin.x).abs() < 0.01
        && (lhs.origin.y - rhs.origin.y).abs() < 0.01
        && (lhs.size.width - rhs.size.width).abs() < 0.01
        && (lhs.size.height - rhs.size.height).abs() < 0.01
}

#[cfg(target_os = "macos")]
impl MacTitlebarButtons {
    fn current_buttons(window: &NSWindow) -> Vec<Retained<NSButton>> {
        [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ]
        .into_iter()
        .filter_map(|kind| window.standardWindowButton(kind))
        .collect()
    }

    fn install(
        ns_window: &Retained<NSWindow>,
        ui_scale: f64,
        tab_position: TabBarPosition,
    ) -> Option<Retained<Self>> {
        use objc2_foundation::MainThreadMarker;

        let mtm = MainThreadMarker::new()?;
        // The GPU chrome owns the toolbar/tab-bar drag interactions. Disabling
        // AppKit's native titlebar drag prevents it from stealing mouse drags
        // from tabs while `performWindowDragWithEvent` still works for empty
        // toolbar areas.
        ns_window.setMovable(false);
        let buttons = Self::current_buttons(ns_window);
        let first = buttons.first()?;
        let titlebar_view = unsafe { first.superview() }?;
        titlebar_view.setPostsFrameChangedNotifications(true);
        let first_frame = first.frame();

        let this = Self::alloc(mtm).set_ivars(MacTitlebarButtonsIvars {
            window: ns_window.clone(),
            ui_scale: Cell::new(ui_scale),
            tab_position: Cell::new(tab_position),
            natural_center_x: Cell::new(first_frame.origin.x + first_frame.size.width * 0.5),
            natural_center_y: Cell::new(first_frame.origin.y + first_frame.size.height * 0.5),
            native_container_height: Cell::new(
                (unsafe { titlebar_view.superview() })
                    .map(|container| container.frame().size.height)
                    .unwrap_or(32.0),
            ),
            repositioning: Cell::new(false),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };

        let center = NSNotificationCenter::defaultCenter();
        let observer: &AnyObject = &this;
        let titlebar_obj: &AnyObject = &titlebar_view;
        let ns_window_ref: &NSWindow = ns_window;
        let window_obj: &AnyObject = ns_window_ref;
        unsafe {
            center.addObserver_selector_name_object(
                observer,
                sel!(layoutChanged:),
                Some(NSViewFrameDidChangeNotification),
                Some(titlebar_obj),
            );
            for name in [
                NSWindowDidResizeNotification,
                NSWindowDidBecomeKeyNotification,
                NSWindowDidBecomeMainNotification,
                NSWindowDidDeminiaturizeNotification,
                NSWindowDidExitFullScreenNotification,
            ] {
                center.addObserver_selector_name_object(
                    observer,
                    sel!(layoutChanged:),
                    Some(name),
                    Some(window_obj),
                );
            }
        }
        this.reposition();
        Some(this)
    }

    fn reposition(&self) {
        let ivars = self.ivars();
        if ivars.repositioning.get() {
            return;
        }
        ivars.repositioning.set(true);
        if ivars
            .window
            .styleMask()
            .contains(NSWindowStyleMask::FullScreen)
        {
            ivars.repositioning.set(false);
            return;
        }
        ivars.window.setMovable(false);
        let buttons = Self::current_buttons(&ivars.window);
        if let Some(first) = buttons.first()
            && let Some(titlebar_view) = (unsafe { first.superview() })
            && let Some(container) = (unsafe { titlebar_view.superview() })
        {
            let button_height = first.frame().size.height;
            if button_height > 0.0 {
                let window_size = ivars.window.frame().size;
                let (target_x, target_y, target_width, target_height) = titlebar_container_frame(
                    window_size.width,
                    window_size.height,
                    ivars.ui_scale.get(),
                    ivars.window.backingScaleFactor(),
                    ivars.tab_position.get(),
                    ivars.natural_center_x.get(),
                    ivars.natural_center_y.get(),
                    ivars.native_container_height.get(),
                );
                let container_frame = container.frame();
                if (container_frame.origin.x - target_x).abs() > 0.01
                    || (container_frame.origin.y - target_y).abs() > 0.01
                    || (container_frame.size.width - target_width).abs() > 0.01
                    || (container_frame.size.height - target_height).abs() > 0.01
                {
                    container.setFrame(NSRect::new(
                        NSPoint::new(target_x, target_y),
                        NSSize::new(target_width, target_height),
                    ));
                }
                let bounds = container.bounds().size;
                let titlebar_frame = titlebar_view.frame();
                if (titlebar_frame.origin.x).abs() > 0.01
                    || (titlebar_frame.origin.y).abs() > 0.01
                    || (titlebar_frame.size.height - bounds.height).abs() > 0.01
                    || (titlebar_frame.size.width - bounds.width).abs() > 0.01
                {
                    titlebar_view.setFrame(NSRect::new(
                        NSPoint::new(0.0, 0.0),
                        NSSize::new(bounds.width, bounds.height),
                    ));
                }
                let natural_center_y = ivars.natural_center_y.get();
                for button in &buttons {
                    let frame = button.frame();
                    let target_button_y = natural_center_y - frame.size.height * 0.5;
                    if (frame.origin.y - target_button_y).abs() > 0.01 {
                        button.setFrameOrigin(NSPoint::new(frame.origin.x, target_button_y));
                    }
                }
                if let Some(theme) = unsafe { container.superview() } {
                    Self::sync_cluster_tracking(&theme, &buttons);
                }
            }
        }
        ivars.repositioning.set(false);
    }

    fn sync_cluster_tracking(theme: &NSView, buttons: &[Retained<NSButton>]) {
        let (Some(first), Some(last)) = (buttons.first(), buttons.last()) else {
            return;
        };
        let first_rect = first.convertRect_toView(first.bounds(), Some(theme));
        let last_rect = last.convertRect_toView(last.bounds(), Some(theme));
        let target = titlebar_cluster_tracking_rect(first_rect, last_rect);
        let mut has_target = false;
        let areas = theme.trackingAreas();
        for area in areas.iter() {
            let Some(owner) = area.owner() else {
                continue;
            };
            let owner_is_theme = std::ptr::eq(
                Retained::as_ptr(&owner).cast::<NSView>(),
                theme as *const NSView,
            );
            let options = area.options();
            let is_cluster = owner_is_theme
                && options.contains(NSTrackingAreaOptions::MouseEnteredAndExited)
                && !options.contains(NSTrackingAreaOptions::MouseMoved);
            if !is_cluster {
                continue;
            }
            if rect_approx_eq(area.rect(), target) {
                has_target = true;
            } else {
                theme.removeTrackingArea(&area);
            }
        }
        if !has_target {
            let theme_obj: &AnyObject = unsafe { &*(theme as *const NSView).cast::<AnyObject>() };
            let tracking = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    target,
                    NSTrackingAreaOptions::MouseEnteredAndExited
                        | NSTrackingAreaOptions::ActiveAlways,
                    Some(theme_obj),
                    None,
                )
            };
            theme.addTrackingArea(&tracking);
        }
    }

    fn set_layout(&self, tab_position: TabBarPosition, ui_scale: f64) {
        let ivars = self.ivars();
        ivars.tab_position.set(tab_position);
        ivars.ui_scale.set(ui_scale);
        self.reposition();
    }

    fn set_visible(&self, visible: bool) {
        for button in Self::current_buttons(&self.ivars().window) {
            button.setHidden(!visible);
        }
        self.reposition();
    }
}

#[cfg(target_os = "macos")]
impl Drop for MacTitlebarButtons {
    fn drop(&mut self) {
        let center = NSNotificationCenter::defaultCenter();
        unsafe {
            center.removeObserver(self);
        }
    }
}

/// Returns true when any configured font family changed, requiring cell
/// metrics and glyph caches to be rebuilt even if the font size is unchanged.
fn font_family_changed(previous: &FontFamily, current: &FontFamily) -> bool {
    previous.perso_arabic != current.perso_arabic
        || previous.latin != current.latin
        || previous.cjk != current.cjk
}

impl Context {
    /// Creates a new main-window context, including the application window.
    pub fn new(conf: Config, event_loop: &dyn ActiveEventLoop) -> Result<Self> {
        Self::new_with_mode(conf, event_loop, AppMode::Main)
    }

    /// Creates a context for the requested window mode.
    pub fn new_with_mode(
        mut conf: Config,
        event_loop: &dyn ActiveEventLoop,
        mode: AppMode,
    ) -> Result<Self> {
        Self::apply_app_icon();
        let profile = WindowProfile::for_mode(mode, &conf);
        if matches!(mode, AppMode::Quick) {
            conf.tab.position = profile.tab_bar_position;
            conf.window.decorations = Decorations::Hidden;
        }
        conf.window.toolbar = profile.tab_bar_visible;

        let mac_integrated_titlebar = cfg!(target_os = "macos")
            && matches!(mode, AppMode::Main)
            && matches!(conf.window.decorations, Decorations::Custom);
        let native_window_frame = (matches!(conf.window.decorations, Decorations::Native)
            && profile.show_decorations)
            || mac_integrated_titlebar;
        let mut attrs = WindowAttributes::default()
            .with_title(env!("CARGO_PKG_NAME"))
            .with_transparent(true)
            .with_resizable(matches!(mode, AppMode::Main))
            .with_visible(false)
            .with_window_level(if matches!(mode, AppMode::Quick) {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            })
            .with_enabled_buttons(if profile.show_controls {
                WindowButtons::all()
            } else {
                WindowButtons::empty()
            })
            .with_decorations(native_window_frame);

        #[cfg(target_os = "macos")]
        {
            // On macOS, winit implements `with_maximized(true)` via a deferred
            // `NSWindow.zoom:` call that plays a visible resize animation after
            // the window is shown. Size and position directly to the main
            // screen's visible frame instead so it opens immediately maximized
            // with zero animation.
            if conf.window.maximized && matches!(mode, AppMode::Main) {
                if let Some((x, y, w, h)) = Self::macos_visible_frame() {
                    attrs = attrs
                        .with_position(LogicalPosition::new(x, y))
                        .with_surface_size(LogicalSize::new(w, h));
                } else {
                    attrs = attrs.with_maximized(true);
                }
            }
            if mac_integrated_titlebar {
                attrs = attrs.with_platform_attributes(Box::new(
                    WindowAttributesMacOS::default()
                        .with_titlebar_transparent(true)
                        .with_fullsize_content_view(true)
                        .with_title_hidden(true),
                ));
            }
        }

        #[cfg(target_os = "linux")]
        {
            use winit::platform::{
                wayland::{ActiveEventLoopExtWayland, WindowAttributesWayland},
                x11::WindowAttributesX11,
            };

            attrs = attrs.with_maximized(conf.window.maximized && matches!(mode, AppMode::Main));
            if let Some(icon) = Self::load_linux_window_icon() {
                attrs = attrs.with_window_icon(Some(icon));
            }
            if event_loop.is_wayland() {
                attrs = attrs.with_platform_attributes(Box::new(
                    WindowAttributesWayland::default()
                        .with_name(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_NAME")),
                ));
            } else {
                attrs = attrs.with_platform_attributes(Box::new(
                    WindowAttributesX11::default()
                        .with_name(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_NAME")),
                ));
            }
        }

        let window = Arc::new(event_loop.create_window(attrs)?);
        #[cfg(target_os = "macos")]
        let mac_titlebar_buttons = if mac_integrated_titlebar {
            Self::configure_macos_integrated_titlebar(
                window.as_ref().as_ref(),
                conf.scale_factor,
                conf.tab.position,
            )
        } else {
            None
        };
        let event_loop_proxy = event_loop.create_proxy();

        let screen = Screen {
            scale_factor: (window.scale_factor() * conf.scale_factor) as _,
            width: window.surface_size().width.max(1),
            height: window.surface_size().height.max(1),
        };

        let font_size = conf.terminal.font_size;
        let os_dark = Self::os_is_dark(window.as_ref().as_ref());
        let theme = conf.resolve_theme(os_dark);
        window.set_theme(Self::desired_window_theme(conf.theme.is_inherit(), &theme));
        #[cfg(target_os = "macos")]
        if let Some(buttons) = mac_titlebar_buttons.as_ref() {
            buttons.set_visible(conf.window.toolbar);
        }
        Self::publish_theme_colors_for(&theme);

        Ok(Self {
            mode,
            profile,
            tab_bar_user_visible: true,
            quick_events: None,
            os_dark,
            theme,
            shell: Self::create_shell(&conf),
            glyph_size: Self::measure_glyph(&conf, font_size, screen.scale_factor),
            font_size,
            config: conf,
            key_modifiers: ModifiersState::empty(),
            keyboard_encoder: KeyboardEncoder::default(),
            screen,
            #[cfg(target_os = "macos")]
            mac_titlebar_buttons,
            window,
            event_loop_proxy: event_loop_proxy.clone(),
            pty_pool: Arc::new(ThreadPool::new(
                0,
                EventLoopConfig::default(),
                event_loop_proxy,
            )?),
        })
    }

    /// Reloads the configuration and updates the engine.
    pub fn reload_config(&mut self, engine: &mut Engine, conf_path: &str) -> Result<bool> {
        let mut conf = Config::new(conf_path)?;
        let profile = WindowProfile::for_mode_with_tab_bar_visible(
            self.mode,
            &conf,
            self.tab_bar_user_visible,
        );
        if matches!(self.mode, AppMode::Quick) {
            conf.tab.position = profile.tab_bar_position;
            conf.window.decorations = Decorations::Hidden;
        }
        conf.window.toolbar = profile.tab_bar_visible;
        let os_dark = Self::os_is_dark(self.window.as_ref().as_ref());
        let new_theme = conf.resolve_theme(os_dark);
        let is_theme_changed = self.theme != new_theme
            || self.os_dark != os_dark
            || self.config.theme.is_inherit() != conf.theme.is_inherit();
        let decorations_style_changed = self.config.window.decorations != conf.window.decorations;
        let is_decorations_changed =
            self.config.window.toolbar != conf.window.toolbar || decorations_style_changed;
        let is_tab_position_changed = self.config.tab.position != conf.tab.position;
        let is_pane_changed = self.config.pane.border != conf.pane.border
            || self.config.pane.focused_color != conf.pane.focused_color
            || (self.config.pane.padding - conf.pane.padding).abs() > f32::EPSILON;
        let scale_factor_changed =
            (self.config.scale_factor - conf.scale_factor).abs() > f64::EPSILON;
        let is_font_changed = (self.config.terminal.font_size - conf.terminal.font_size).abs()
            > f32::EPSILON
            || scale_factor_changed
            || font_family_changed(
                &self.config.terminal.font_family,
                &conf.terminal.font_family,
            );

        self.os_dark = os_dark;
        self.theme = new_theme;
        self.shell = Self::create_shell(&conf);
        self.window.set_theme(Self::desired_window_theme(
            conf.theme.is_inherit(),
            &self.theme,
        ));
        #[cfg(target_os = "macos")]
        if let Some(buttons) = self.mac_titlebar_buttons.as_ref() {
            buttons.set_visible(conf.window.toolbar);
            if scale_factor_changed || is_tab_position_changed {
                buttons.set_layout(conf.tab.position, conf.scale_factor);
            }
        }
        if is_font_changed {
            self.font_size = conf.terminal.font_size;
            self.screen.scale_factor = (self.window.scale_factor() * conf.scale_factor) as f32;
            self.glyph_size = Self::measure_glyph(&conf, self.font_size, self.screen.scale_factor);
            let tab_bar = &mut engine.renderer.chrome.pipeline.bindings.tab_bar;
            for pane_state in tab_bar.panes.values_mut() {
                pane_state.set_glyph_metrics(self.glyph_size.0, self.glyph_size.1);
            }
            engine.renderer.term.clear_caches();
        }
        self.config = conf;
        self.profile = profile;
        self.publish_theme_colors();
        if matches!(self.mode, AppMode::Main)
            && let Err(err) = controller::sync_from_config(conf_path)
        {
            warn!(error = %err, path = conf_path, "failed to sync quick terminal lifecycle on reload");
        }

        engine.update_config(self);
        if scale_factor_changed {
            // Screen uniforms drive shader-side scaling/positioning for chrome,
            // menus, tabs, panes and floating surfaces. Refresh them (and the
            // surface config) immediately so live scale-factor changes keep
            // backgrounds, text, and hitboxes aligned.
            engine.configure(self);
        }
        if decorations_style_changed {
            engine.show_toast(
                self,
                render::toast_restart_message(),
                Some(ToastAction::Restart),
            );
        }
        let changed = is_theme_changed
            || is_decorations_changed
            || is_pane_changed
            || is_font_changed
            || is_tab_position_changed;
        if changed {
            self.window.request_redraw();
        }
        Ok(changed)
    }

    /// Toggles the in-memory tab-bar visibility when configuration permits
    /// the tab bar. Returns false when the action is unavailable/no-op.
    pub fn toggle_tab_bar(&mut self) -> bool {
        if !self.profile.toggle_tab_bar() {
            return false;
        }
        self.tab_bar_user_visible = self.profile.tab_bar_visible;
        self.config.window.toolbar = self.profile.tab_bar_visible;
        #[cfg(target_os = "macos")]
        if let Some(buttons) = self.mac_titlebar_buttons.as_ref() {
            buttons.set_visible(self.config.window.toolbar);
        }
        true
    }

    /// Publishes the active theme's dark/light flag and default fg/bg RGB
    /// colors to PTY VTE handlers so TUI apps receive accurate OSC 10/11 and
    /// DSR 996 color-scheme responses.
    pub fn publish_theme_colors(&self) {
        Self::publish_theme_colors_for(&self.theme);
    }

    /// Returns the active resolved theme.
    pub fn active_theme(&self) -> &ColorTheme {
        &self.theme
    }

    fn desired_window_theme(inherit: bool, theme: &ColorTheme) -> Option<WindowTheme> {
        if inherit {
            None
        } else if has_dark_primary_text(theme) {
            Some(WindowTheme::Light)
        } else {
            Some(WindowTheme::Dark)
        }
    }

    /// Re-centers the native macOS traffic-light buttons in the active tab bar.
    pub fn reposition_mac_titlebar_buttons(&self) {
        #[cfg(target_os = "macos")]
        if let Some(buttons) = self.mac_titlebar_buttons.as_ref() {
            buttons.reposition();
        }
    }

    /// Keeps native window chrome in sync with the selected theme.
    pub fn sync_native_theme(&self) {
        self.window.set_theme(Self::desired_window_theme(
            self.config.theme.is_inherit(),
            &self.theme,
        ));
        self.reposition_mac_titlebar_buttons();
    }

    /// Returns whether the OS itself currently prefers a dark theme. This is
    /// independent of any explicit Navix theme override.
    fn os_is_dark(window: &dyn Window) -> bool {
        #[cfg(target_os = "macos")]
        if let Some(mtm) = MainThreadMarker::new() {
            let app = NSApplication::sharedApplication(mtm);
            let name = app.effectiveAppearance().name().to_string();
            return name.to_ascii_lowercase().contains("dark");
        }
        !matches!(window.theme(), Some(WindowTheme::Light))
    }

    /// Sets the OS window title and restores macOS titlebar button centering;
    /// AppKit re-lays out the standard buttons whenever the title changes.
    pub fn set_window_title(&self, title: &str) {
        self.window.set_title(title);
        #[cfg(target_os = "macos")]
        if let Some(buttons) = self.mac_titlebar_buttons.as_ref() {
            buttons.reposition();
        }
    }

    fn publish_theme_colors_for(theme: &ColorTheme) {
        let fg = &theme.surface.primary.foreground;
        let bg = &theme.surface.primary.background;
        let to_rgb = |c: &Color| {
            (
                (c.red.clamp(0.0, 1.0) * 255.0).round() as u8,
                (c.green.clamp(0.0, 1.0) * 255.0).round() as u8,
                (c.blue.clamp(0.0, 1.0) * 255.0).round() as u8,
            )
        };
        let mut palette = [(0u8, 0u8, 0u8); 16];
        for (i, slot) in palette.iter_mut().enumerate() {
            if let Some(c) = theme.palettes.from_index(i as u32) {
                *slot = to_rgb(c);
            }
        }
        state::publish_theme_colors(
            !has_dark_primary_text(theme),
            to_rgb(fg),
            to_rgb(bg),
            palette,
        );
    }

    fn create_shell(conf: &Config) -> Arc<Shell> {
        Arc::new(
            conf.terminal
                .shell
                .as_ref()
                .and_then(|conf| {
                    Shell::new(
                        &conf.command,
                        &conf.args,
                        &conf.envs,
                        conf.login,
                        conf.integration,
                    )
                    .map_err(|err| {
                        error!(error = %err, "failed to create shell command");
                        err
                    })
                    .ok()
                })
                .unwrap_or_default(),
        )
    }

    /// Measures monospace glyph size using the config's font system and snaps
    /// it to exact physical pixel multiples so adjacent cell backgrounds and
    /// rows align with zero seams and exact GPU scroll blits.
    pub fn measure_glyph(conf: &Config, font_size: f32, scale_factor: f32) -> (f32, f32) {
        let (w, h) =
            if let Ok(mut font_system) = conf.terminal.font_family.font_system().try_borrow_mut() {
                Config::glyph_size(&mut font_system, &conf.terminal.font_family, font_size)
            } else {
                let mut font_system = FontSystem::new();
                font_system.db_mut().load_system_fonts();
                Config::glyph_size(&mut font_system, &conf.terminal.font_family, font_size)
            };
        let sf = scale_factor.max(1.0);
        (
            (w * sf).round().max(1.0) / sf,
            (h * sf).round().max(1.0) / sf,
        )
    }

    /// Configures the custom full-size titlebar used by the normal macOS
    /// window: removes the titlebar separator and centers the standard window
    /// buttons inside the tab bar height.
    #[cfg(target_os = "macos")]
    fn configure_macos_integrated_titlebar(
        window: &dyn Window,
        ui_scale: f64,
        tab_position: TabBarPosition,
    ) -> Option<Retained<MacTitlebarButtons>> {
        use objc2::{msg_send, sel};
        use objc2_app_kit::NSTitlebarSeparatorStyle;
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

        let handle = window.window_handle().ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return None;
        };
        let view = unsafe { Retained::retain(appkit.ns_view.as_ptr().cast::<NSView>()) }?;
        let ns_window = view.window()?;
        let selector = sel!(setTitlebarSeparatorStyle:);
        let responds: bool = unsafe { msg_send![&*ns_window, respondsToSelector: selector] };
        if responds {
            ns_window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
        }
        MacTitlebarButtons::install(&ns_window, ui_scale, tab_position)
    }

    #[cfg(target_os = "macos")]
    fn macos_titlebar_center_from_top(ui_scale: f64) -> f64 {
        f64::from(TOOLBAR_HEIGHT) * ui_scale * 0.5
    }

    /// Returns `(x, y, width, height)` in top-left logical coordinates for the
    /// main macOS screen's usable area (excluding menu bar and Dock).
    #[cfg(target_os = "macos")]
    fn macos_visible_frame() -> Option<(f64, f64, f64, f64)> {
        use objc2_app_kit::NSScreen;
        use objc2_foundation::MainThreadMarker;

        let mtm = MainThreadMarker::new()?;
        let screen = NSScreen::mainScreen(mtm)?;
        let full = screen.frame();
        let visible = screen.visibleFrame();
        let x = visible.origin.x;
        let y = full.origin.y + full.size.height - (visible.origin.y + visible.size.height);
        let w = visible.size.width;
        let h = visible.size.height;
        (w > 0.0 && h > 0.0).then_some((x, y, w, h))
    }

    /// Sets the macOS Dock icon directly from the embedded PNG so even bare
    /// binaries (`cargo run`) display the Navix icon.
    #[cfg(target_os = "macos")]
    fn apply_app_icon() {
        use objc2::AnyThread;
        use objc2_app_kit::{NSApplication, NSImage};
        use objc2_foundation::{MainThreadMarker, NSData};

        const ICON_PNG: &[u8] = include_bytes!("../../assets/icon-256.png");
        if let Some(mtm) = MainThreadMarker::new() {
            let data = NSData::with_bytes(ICON_PNG);
            if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
                let app = NSApplication::sharedApplication(mtm);
                unsafe { app.setApplicationIconImage(Some(&image)) };
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn apply_app_icon() {}

    #[cfg(target_os = "linux")]
    fn load_linux_window_icon() -> Option<Icon> {
        const ICON_PNG: &[u8] = include_bytes!("../../assets/icon-256.png");
        let img = image::load_from_memory(ICON_PNG).ok()?.into_rgba8();
        let (w, h) = img.dimensions();
        RgbaIcon::new(img.into_raw(), w, h).ok().map(Into::into)
    }
}

impl Screen {
    /// Returns the logical width of the screen.
    pub fn logical_width(&self) -> f32 {
        self.width as f32 / self.scale_factor
    }

    /// Returns the logical height of the screen.
    pub fn logical_height(&self) -> f32 {
        self.height as f32 / self.scale_factor
    }
}

#[cfg(test)]
mod font_family_change_tests {
    use super::font_family_changed;
    use crate::manifest::FontFamily;

    #[cfg(target_os = "macos")]
    #[test]
    fn titlebar_buttons_follow_tab_bar_position() {
        use super::titlebar_container_frame;
        use crate::manifest::TabBarPosition;

        let (w, h) = (1200.0, 800.0);
        // Native macOS 27 traffic lights: 14 pt buttons at natural x=9, y=9.
        let (cx, cy) = (16.0, 16.0);
        let close_center = |frame: (f64, f64, f64, f64)| (frame.0 + cx, frame.1 + cy);

        let top = titlebar_container_frame(w, h, 1.0, 2.0, TabBarPosition::Top, cx, cy, 32.0);
        let left = titlebar_container_frame(w, h, 1.0, 2.0, TabBarPosition::Left, cx, cy, 32.0);
        let bottom = titlebar_container_frame(w, h, 1.0, 2.0, TabBarPosition::Bottom, cx, cy, 32.0);
        let right = titlebar_container_frame(w, h, 1.0, 2.0, TabBarPosition::Right, cx, cy, 32.0);

        assert_eq!(top, left);
        assert_eq!(top.3, 32.0);
        assert_eq!(top.2, w);
        assert!((close_center(top).0 - 20.5).abs() < f64::EPSILON);
        assert!((close_center(top).1 - (h - 20.5)).abs() < f64::EPSILON);
        assert!((close_center(bottom).0 - 20.5).abs() < f64::EPSILON);
        assert!((close_center(bottom).1 - 20.5).abs() < f64::EPSILON);
        assert!((close_center(right).0 - (w - 220.0 + 20.5)).abs() < f64::EPSILON);
        assert!((close_center(right).1 - (h - 20.5)).abs() < f64::EPSILON);
        assert_eq!(bottom.3, 32.0);
        assert!(bottom.1 >= 0.0);

        // Pixel-snap container origins on 1x displays for crisp native controls.
        let snapped = titlebar_container_frame(w, h, 1.0, 1.0, TabBarPosition::Top, cx, cy, 32.0);
        assert!((snapped.0 - snapped.0.round()).abs() < f64::EPSILON);
        assert!((snapped.1 - snapped.1.round()).abs() < f64::EPSILON);
        assert!((super::Context::macos_titlebar_center_from_top(1.0) - 20.5).abs() < f64::EPSILON);
        assert!((super::Context::macos_titlebar_center_from_top(1.5) - 30.75).abs() < f64::EPSILON);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn titlebar_tracking_area_covers_gaps_between_buttons() {
        use objc2_foundation::{NSPoint, NSRect, NSSize};

        use super::titlebar_cluster_tracking_rect;

        let first = NSRect::new(NSPoint::new(10.0, 20.0), NSSize::new(14.0, 14.0));
        let last = NSRect::new(NSPoint::new(56.0, 20.0), NSSize::new(14.0, 14.0));
        let rect = titlebar_cluster_tracking_rect(first, last);
        assert_eq!(rect.origin.x, 10.0);
        assert_eq!(rect.origin.y, 20.0);
        assert_eq!(rect.size.width, 60.0);
        assert_eq!(rect.size.height, 14.0);
        // The gap midpoint between the first two buttons lies inside the
        // cluster tracking area so hover glyphs stay visible between buttons.
        assert!(rect.origin.x <= 33.0 && 33.0 <= rect.origin.x + rect.size.width);
        assert!(rect.origin.y <= 27.0 && 27.0 <= rect.origin.y + rect.size.height);
    }

    #[test]
    fn detects_latin_perso_and_cjk_font_changes() {
        let base = FontFamily::default();
        assert!(!font_family_changed(&base, &FontFamily::default()));

        let mut latin = FontFamily::default();
        latin.latin = Some("JetBrains Mono".to_owned());
        assert!(font_family_changed(&base, &latin));

        let mut perso = FontFamily::default();
        perso.perso_arabic = Some("Noto Sans Arabic".to_owned());
        assert!(font_family_changed(&base, &perso));

        let mut cjk = FontFamily::default();
        cjk.cjk = Some("Hiragino Sans".to_owned());
        assert!(font_family_changed(&base, &cjk));
    }
}
