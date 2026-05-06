use directories::ProjectDirs;
use rolling_file::{BasicRollingFileAppender, RollingConditionBasic};
use std::{env, fs, io, path::Path};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{EnvFilter, fmt::Layer, layer::SubscriberExt, util::SubscriberInitExt};

pub struct Log;

pub enum LogOutput<'a> {
    File(Box<dyn AsRef<Path> + 'a>),
    Stdout,
    Stderr,
}

impl Log {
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
            }
            LogOutput::Stdout => tracing_appender::non_blocking(io::stdout()),
            LogOutput::Stderr => tracing_appender::non_blocking(io::stderr()),
        };

        tracing_subscriber::registry()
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
            .init();

        Ok(guard)
    }

    pub fn path() -> String {
        ProjectDirs::from("org", "navixterm", env!("CARGO_PKG_NAME"))
            .map(|dirs| dirs.data_local_dir().to_path_buf())
            .unwrap_or_else(env::temp_dir)
            .join(concat!(env!("CARGO_PKG_NAME"), ".log"))
            .to_str()
            .map(String::from)
            .unwrap_or_default()
    }
}
