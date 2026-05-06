use crate::{
    gui::App,
    utils::log::{Log, LogOutput},
};
use winit::event_loop::{ControlFlow, EventLoop};

pub struct Terminal;

impl Terminal {
    pub fn run(conf_path: String) -> anyhow::Result<()> {
        // If this is dropped, the background thread for non blocking logger stops and flushes the remaining logs.
        let _log_guard = Log::init(if cfg!(debug_assertions) {
            LogOutput::Stderr
        } else {
            LogOutput::File(Box::new(Log::path()))
        })
        .or_else(|_| Log::init(LogOutput::Stderr));

        let event_loop = EventLoop::new()?;
        event_loop.set_control_flow(ControlFlow::Wait);
        Ok(event_loop.run_app(App::new(conf_path))?)
    }
}
