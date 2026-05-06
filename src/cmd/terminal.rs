use crate::{
    gui::App,
    manifest::{Config, Spec},
    utils::log::{Log, LogOutput},
};
use std::path::Path;
use winit::event_loop::{ControlFlow, EventLoop};

pub struct Terminal;

impl Terminal {
    pub fn run<T>(conf_path: T) -> anyhow::Result<()>
    where
        T: AsRef<Path>,
    {
        let mut errs = Vec::new();

        let conf = Config::new(conf_path.as_ref())
            .map_err(|err| {
                errs.push((
                    format!(
                        "failed to read config, falling back to the default config path={}",
                        conf_path.as_ref().to_string_lossy()
                    ),
                    err,
                ));
            })
            .unwrap_or_default();

        // If this is dropped, the background thread for non blocking logger stops and flushes the remaining logs.
        let _log_guard = match conf.log.as_str() {
            "-" | "" => Ok(None), // Disable logging
            "stderr" => Log::init(LogOutput::Stderr),
            "stdout" => Log::init(LogOutput::Stdout),
            path => Log::init(LogOutput::File(Box::new(path)))
                .map_err(|err| {
                    errs.push((format!("failed to setup log file, falling back to stderr for logging path={path}"), err));
                })
                .or_else(|_| Log::init(LogOutput::Stderr)),
        };

        for (msg, err) in errs.into_iter() {
            tracing::warn!(error = %err, "{}", msg);
        }

        let event_loop = EventLoop::new()?;
        event_loop.set_control_flow(ControlFlow::Wait);
        Ok(event_loop.run_app(App::default())?)
    }
}
