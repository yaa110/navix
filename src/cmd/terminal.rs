use std::path::Path;

use winit::event_loop::{ControlFlow, EventLoop};

use crate::{
    gui::{App, AppMode},
    log::{Log, LogOutput},
};

/// Main terminal process manager.
pub struct Terminal;

impl Terminal {
    /// Initializes the terminal environment and starts the application event loop.
    pub fn run(conf_path: String) -> anyhow::Result<()> {
        Self::run_with_mode(conf_path, AppMode::Main)
    }

    /// Starts the detached Quick Terminal helper event loop.
    pub fn run_quick(conf_path: String) -> anyhow::Result<()> {
        Self::run_with_mode(conf_path, AppMode::Quick)
    }

    fn run_with_mode(conf_path: String, mode: AppMode) -> anyhow::Result<()> {
        // When launched from a desktop launcher (macOS Finder/Spotlight/Dock),
        // the process inherits `/` as its working directory. Switch to `$HOME`
        // so the initial shell tab starts in the user's home directory.
        if std::env::current_dir().is_ok_and(|dir| dir == Path::new("/"))
            && let Some(home) = directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf())
        {
            let _ = std::env::set_current_dir(&home);
        }

        let _log_guard = Log::init(if cfg!(debug_assertions) {
            LogOutput::Stderr
        } else {
            LogOutput::File(Box::new(Log::path()))
        })
        .or_else(|_| Log::init(LogOutput::Stderr));
        let res = (|| -> anyhow::Result<()> {
            let event_loop = EventLoop::new()?;
            event_loop.set_control_flow(ControlFlow::Wait);
            Ok(event_loop.run_app(Box::new(App::new_with_mode(conf_path, mode)))?)
        })();
        if let Err(ref err) = res {
            tracing::error!(error = %err, "failed to run the terminal");
        }
        res
    }
}
