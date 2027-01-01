use std::sync::Arc;

use anyhow::Result;
use cosmic_text::FontSystem;
use navix_pty::EventLoopConfig;
#[cfg(target_os = "macos")]
use objc2::rc::Retained;
#[cfg(target_os = "macos")]
use objc2_app_kit::{NSApplication, NSView, NSWindow, NSWindowButton};
#[cfg(target_os = "macos")]
use objc2_foundation::MainThreadMarker;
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
    mac_window: Option<Retained<NSWindow>>,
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
        let native_window_frame =
            matches!(conf.window.decorations, Decorations::Native) || mac_integrated_titlebar;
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
        let mac_window = if mac_integrated_titlebar {
            Self::configure_macos_integrated_titlebar(window.as_ref().as_ref())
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
            mac_window,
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
        #[cfg(target_os = "macos")]
        let linux_image_changed = self.config.linux_machine.image_changed(&conf.linux_machine);
        #[cfg(target_os = "macos")]
        let linux_keep_running_enabled =
            !self.config.linux_machine.keep_running && conf.linux_machine.keep_running;
        #[cfg(target_os = "macos")]
        let linux_keep_running_disabled =
            self.config.linux_machine.keep_running && !conf.linux_machine.keep_running;
        #[cfg(target_os = "macos")]
        let old_linux_paths =
            crate::linux_vm::paths::VmPaths::new(self.config.linux_machine.resolved_storage_path());
        #[cfg(target_os = "macos")]
        let linux_mounts_changed = self.config.linux_machine.mounts != conf.linux_machine.mounts;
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
        #[cfg(target_os = "macos")]
        if matches!(self.mode, AppMode::Main) {
            use crate::gui::render::operators::TabOperator;
            let has_linux_tabs = engine.has_linux_tabs();
            if linux_image_changed {
                if has_linux_tabs {
                    engine
                        .renderer
                        .chrome
                        .pipeline
                        .bindings
                        .tab_bar
                        .set_linux_tabs_restarting(true);
                }
                if has_linux_tabs || self.config.linux_machine.keep_running {
                    crate::linux_vm::client::spawn_restart_for_image_change(
                        conf_path.to_owned(),
                        old_linux_paths,
                        self.config.linux_machine.clone(),
                        has_linux_tabs,
                        self.event_loop_proxy.clone(),
                    );
                }
            } else if linux_keep_running_enabled {
                crate::linux_vm::client::spawn_start_keep_running(
                    conf_path.to_owned(),
                    self.config.linux_machine.clone(),
                    has_linux_tabs,
                    self.event_loop_proxy.clone(),
                );
            } else if linux_keep_running_disabled {
                if !has_linux_tabs {
                    let paths = crate::linux_vm::paths::VmPaths::new(
                        self.config.linux_machine.resolved_storage_path(),
                    );
                    crate::linux_vm::client::spawn_shutdown_vm(paths);
                }
            } else if linux_mounts_changed
                && (has_linux_tabs || self.config.linux_machine.keep_running)
            {
                crate::linux_vm::client::spawn_sync_mounts(
                    self.config.linux_machine.clone(),
                    self.event_loop_proxy.clone(),
                );
            }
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

    /// Keeps the native macOS titlebar buttons hidden while our themed GPU
    /// controls are used.
    pub fn ensure_mac_controls_hidden(&self) {
        #[cfg(target_os = "macos")]
        if let Some(window) = self.mac_window.as_ref() {
            Self::hide_native_mac_controls(window);
        }
    }

    /// Keeps native window chrome in sync with the selected theme.
    pub fn sync_native_theme(&self) {
        self.window.set_theme(Self::desired_window_theme(
            self.config.theme.is_inherit(),
            &self.theme,
        ));
        self.ensure_mac_controls_hidden();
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

    /// Sets the OS window title.
    pub fn set_window_title(&self, title: &str) {
        self.window.set_title(title);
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
    /// window: removes the titlebar separator and hides AppKit's native
    /// traffic lights because the themed GPU controls manage them instead.
    #[cfg(target_os = "macos")]
    fn configure_macos_integrated_titlebar(window: &dyn Window) -> Option<Retained<NSWindow>> {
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
        ns_window.setMovable(false);
        Self::hide_native_mac_controls(&ns_window);
        Some(ns_window)
    }

    #[cfg(target_os = "macos")]
    fn hide_native_mac_controls(ns_window: &NSWindow) {
        for kind in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            if let Some(button) = ns_window.standardWindowButton(kind) {
                button.setHidden(true);
            }
        }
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
