use std::process::ExitCode;

use clap::Parser;
use zepix::cmd::{Args, Terminal};

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("This application only supports Linux and macOS.");

/// Application entry point for the Zepix terminal emulator.
fn main() -> ExitCode {
    let args = Args::parse();

    match args.command {
        Some(zepix::cmd::Commands::Config { config }) => {
            let conf_path = config.unwrap_or(args.config);
            if let Err(err) = zepix_settings::run_config_tui::<
                zepix::manifest::Config,
                zepix::settings_host::ZepixHost,
            >(&conf_path)
            {
                eprintln!("failed to run settings editor: {err}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        },
        Some(zepix::cmd::Commands::Run { config }) => {
            let conf_path = config.unwrap_or(args.config);
            if let Err(err) = Terminal::run(conf_path) {
                eprintln!("failed to run the terminal: {err}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        },
        None => {
            if let Err(err) = Terminal::run(args.config) {
                eprintln!("failed to run the terminal: {err}");
                return ExitCode::FAILURE;
            }
        },
    }

    ExitCode::SUCCESS
}
