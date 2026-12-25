use winit::event_loop::{ControlFlow, EventLoop};

use crate::{
    gui::App,
    log::{Log, LogOutput},
};

/// Main terminal process manager.
pub struct Terminal;

impl Terminal {
    /// Initializes the terminal environment and starts the application event loop.
    pub fn run(conf_path: String) -> anyhow::Result<()> {
        let _log_guard = Log::init(if cfg!(debug_assertions) {
            LogOutput::Stderr
        } else {
            LogOutput::File(Box::new(Log::path()))
        })
        .or_else(|_| Log::init(LogOutput::Stderr));
        let res = (|| -> anyhow::Result<()> {
            let event_loop = EventLoop::new()?;
            event_loop.set_control_flow(ControlFlow::Wait);
            Ok(event_loop.run_app(Box::new(App::new(conf_path)))?)
        })();
        if let Err(ref err) = res {
            tracing::error!(error = %err, "failed to run the terminal");
        }
        res
    }
}
