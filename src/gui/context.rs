use crate::{
    gui::render::Engine,
    manifest::{Appearance, Config, Decorations, Spec},
    pty::{Shell, ThreadPool},
};
use navix_pty::EventLoopConfig;
use std::sync::Arc;
use winit::{
    event_loop::ActiveEventLoop,
    keyboard::ModifiersState,
    window::{Theme, Window, WindowAttributes, WindowButtons},
};

/// Shared state for the GUI and renderer.
pub struct Context {
    pub config: Config,
    pub window: Arc<Box<dyn Window>>,
    pub screen: Screen,
    pub is_dark: bool,
    pub key_modifiers: ModifiersState,
    pub pty_pool: Arc<ThreadPool>,
    pub shell: Arc<Shell>,
}

/// Physical screen dimensions and scale factor.
pub struct Screen {
    pub scale_factor: f32,
    pub width: u32,
    pub height: u32,
}

impl Context {
    /// Creates a new context, including the application window.
    pub fn new(conf: Config, event_loop: &dyn ActiveEventLoop) -> anyhow::Result<Self> {
        let window = Arc::new(
            event_loop.create_window(
                WindowAttributes::default()
                    .with_title(env!("CARGO_PKG_NAME"))
                    .with_transparent(true)
                    .with_resizable(true)
                    .with_visible(false)
                    .with_maximized(conf.window.maximized)
                    .with_enabled_buttons(WindowButtons::all())
                    .with_decorations(matches!(conf.window.decorations, Decorations::Native)),
            )?,
        );

        let screen = Screen {
            scale_factor: (window.scale_factor() * conf.scale_factor) as _,
            width: window.surface_size().width.max(1),
            height: window.surface_size().height.max(1),
        };

        Ok(Self {
            is_dark: match conf.appearance {
                Appearance::System => matches!(window.theme(), Some(Theme::Dark)),
                Appearance::Light => false,
                Appearance::Dark => true,
            },
            shell: Self::create_shell(&conf),
            config: conf,
            key_modifiers: ModifiersState::empty(),
            screen,
            window,
            pty_pool: Arc::new(ThreadPool::new(0, EventLoopConfig::default())?),
        })
    }

    /// Reloads the configuration and updates the engine.
    pub fn reload_config(&mut self, engine: &mut Engine, conf_path: &str) -> anyhow::Result<bool> {
        let conf = Config::new(conf_path)?;
        let is_dark = match conf.appearance {
            Appearance::System => matches!(self.window.theme(), Some(Theme::Dark)),
            Appearance::Light => false,
            Appearance::Dark => true,
        };

        let is_appearance_changed = self.config.theme != conf.theme || self.is_dark != is_dark;
        let is_decorations_changed = self.config.window.toolbar != conf.window.toolbar
            || self.config.window.decorations != conf.window.decorations;
        let is_pane_changed = self.config.pane.border != conf.pane.border
            || self.config.pane.focused_color != conf.pane.focused_color;
        self.is_dark = is_dark;
        self.shell = Self::create_shell(&conf);
        self.config = conf;

        engine.update_config(self);
        Ok(is_appearance_changed || is_decorations_changed || is_pane_changed)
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
                        tracing::error!(error = %err, "failed to create shell command");
                        err
                    })
                    .ok()
                })
                .unwrap_or_default(),
        )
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
