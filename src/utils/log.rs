use std::{env, fs, io, path::Path};

use directories::ProjectDirs;
use rolling_file::{BasicRollingFileAppender, RollingConditionBasic};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{EnvFilter, fmt::Layer, layer::SubscriberExt, util::SubscriberInitExt};

/// Logging subsystem initialization.
pub struct Log;

/// Defines where log output should be directed.
pub enum LogOutput<'a> {
    /// Log to a file at the specified path.
    File(Box<dyn AsRef<Path> + 'a>),
    /// Log to standard output.
    Stdout,
    /// Log to standard error.
    Stderr,
}

impl Log {
    /// Initializes the global tracing subscriber.
    ///
    /// Returns a `WorkerGuard` that must be kept alive for the duration of the
    /// application to ensure logs are flushed.
    pub fn init(output: LogOutput) -> anyhow::Result<WorkerGuard> {
        let (writer, guard) = match &output {
            LogOutput::File(path) => {
                if let Some(parent) = path.as_ref().as_ref().parent() {
                    let _ = fs::create_dir_all(parent);
                }

                BasicRollingFileAppender::new(
                    path.as_ref(),
                    RollingConditionBasic::new().max_size(10 * 1024 * 1024),
                    1,
                )
                .map(tracing_appender::non_blocking)?
            },
            LogOutput::Stdout => tracing_appender::non_blocking(io::stdout()),
            LogOutput::Stderr => tracing_appender::non_blocking(io::stderr()),
        };

        let _ = tracing_subscriber::registry()
            .with(
                Layer::default()
                    .with_ansi(!matches!(output, LogOutput::File(_)))
                    .with_level(true)
                    .with_writer(writer),
            )
            .with(EnvFilter::new(if cfg!(debug_assertions) {
                concat!["off,", env!("CARGO_PKG_NAME"), "=debug"]
            } else {
                concat!["off,", env!("CARGO_PKG_NAME"), "=warn"]
            }))
            .try_init();

        Ok(guard)
    }

    /// Returns the default OS-specific log file path.
    pub fn path() -> String {
        ProjectDirs::from("org", env!("CARGO_PKG_NAME"), "term")
            .map(|dirs| dirs.data_local_dir().to_path_buf())
            .unwrap_or_else(env::temp_dir)
            .join(concat!(env!("CARGO_PKG_NAME"), ".log"))
            .to_str()
            .map(String::from)
            .unwrap_or_default()
    }
}
