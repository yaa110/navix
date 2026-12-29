use std::{env, path::Path};

use anyhow::Result;
use directories::BaseDirs;
use tracing::error;
use winit::event_loop::{ControlFlow, EventLoop};

use crate::{
    gui::{App, AppMode},
    log::{Log, LogOutput},
    quick_terminal::{events::QuickEventQueue, paths},
};

/// Main terminal process manager.
pub struct Terminal;

impl Terminal {
    /// Initializes the terminal environment and starts the application event loop.
    pub fn run(conf_path: String) -> Result<()> {
        Self::run_with_mode(conf_path, AppMode::Main, None)
    }

    /// Starts the detached Quick Terminal helper event loop.
    pub fn run_quick(conf_path: String) -> Result<()> {
        Self::run_with_mode(conf_path, AppMode::Quick, None)
    }

    /// Starts the Quick Terminal helper with an IPC event queue bound to its
    /// winit event loop.
    pub(crate) fn run_quick_with_events(conf_path: String, events: QuickEventQueue) -> Result<()> {
        Self::run_with_mode(conf_path, AppMode::Quick, Some(events))
    }

    fn run_with_mode(
        conf_path: String,
        mode: AppMode,
        quick_events: Option<QuickEventQueue>,
    ) -> Result<()> {
        // When launched from a desktop launcher (macOS Finder/Spotlight/Dock),
        // the process inherits `/` as its working directory. Switch to `$HOME`
        // so the initial shell tab starts in the user's home directory.
        if env::current_dir().is_ok_and(|dir| dir == Path::new("/"))
            && let Some(home) = BaseDirs::new().map(|d| d.home_dir().to_path_buf())
        {
            let _ = env::set_current_dir(&home);
        }

        let _log_guard = Log::init(if cfg!(debug_assertions) {
            LogOutput::Stderr
        } else {
            let path = if matches!(mode, AppMode::Quick) {
                paths::quick_paths()
                    .map(|paths| paths.log.to_string_lossy().into_owned())
                    .unwrap_or_else(Log::path)
            } else {
                Log::path()
            };
            LogOutput::File(Box::new(path))
        })
        .or_else(|_| Log::init(LogOutput::Stderr));
        let res = (|| -> Result<()> {
            let mut builder = EventLoop::builder();
            #[cfg(target_os = "macos")]
            if matches!(mode, AppMode::Quick) {
                use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
                builder
                    .with_activation_policy(ActivationPolicy::Accessory)
                    .with_default_menu(false)
                    .with_activate_ignoring_other_apps(false);
            }
            let event_loop = builder.build()?;
            #[cfg(target_os = "macos")]
            let _termination_delegate = if matches!(mode, AppMode::Main) {
                let delegate = crate::gui::native_menu::install_termination_delegate(
                    event_loop.create_proxy(),
                );
                if delegate.is_none() {
                    error!("failed to install macOS termination delegate");
                }
                delegate
            } else {
                None
            };
            event_loop.set_control_flow(ControlFlow::Wait);
            Ok(event_loop.run_app(Box::new(App::new_with_mode_and_events(
                conf_path,
                mode,
                quick_events,
            )))?)
        })();
        if let Err(ref err) = res {
            error!(error = %err, "failed to run the terminal");
        }
        res
    }
}
