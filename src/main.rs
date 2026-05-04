use clap::Parser;
use navix::{args::Args, chrome::App, config::Config};
use rolling_file::{BasicRollingFileAppender, RollingConditionBasic};
use std::{fs, io, path::Path, process::ExitCode};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{fmt::Layer, layer::SubscriberExt, util::SubscriberInitExt};
use winit::event_loop::{ControlFlow, EventLoop};

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("This application only supports Linux and macOS.");

fn main() -> ExitCode {
    let args = Args::parse();

    if let Err(err) = match args.command {
        Some(_) => {
            // TODO
            Ok(())
        }
        None => run_terminal(args.config.as_str()),
    } {
        tracing::error!(error = %err, "failed to run the terminal");
        return ExitCode::FAILURE;
    };

    ExitCode::SUCCESS
}

fn run_terminal<T>(conf_path: T) -> anyhow::Result<()>
where
    T: AsRef<Path>,
{
    let mut conf_err = None;
    let conf = Config::new(conf_path.as_ref())
        .map_err(|err| {
            conf_err = Some(err);
        })
        .unwrap_or_default();

    // If this is dropped, the background thread for non blocking logger stops and flushes the remaining logs.
    let _log_guard = setup_logger(conf.log.as_str());

    if let Some(err) = conf_err {
        tracing::warn!(
            error = %err, path = ?conf_path.as_ref(),
            "failed to read config, falling back to the default config",
        );
    }

    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Wait);
    Ok(event_loop.run_app(App::default())?)
}

fn setup_logger(path: &str) -> Option<WorkerGuard> {
    if path.is_empty() {
        return None;
    }

    let file_path = Path::new(path);
    if let Some(parent) = file_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let mut appender_err = None;
    let (writer, guard) = BasicRollingFileAppender::new(
        file_path,
        RollingConditionBasic::new().max_size(10 * 1024 * 1024),
        1,
    )
    .map_err(|err| {
        appender_err = Some(err);
    })
    .map(|writer| tracing_appender::non_blocking(writer))
    .unwrap_or_else(|_| tracing_appender::non_blocking(io::stderr()));

    tracing_subscriber::registry()
        .with(
            Layer::default()
                .with_ansi(appender_err.is_some())
                .with_level(true)
                .with_writer(writer),
        )
        .init();

    if let Some(err) = appender_err {
        tracing::warn!(error = %err, path = path, "failed to setup log file");
    }

    Some(guard)
}
