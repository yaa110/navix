use std::process::ExitCode;

use clap::Parser;
use zepix::cmd::{Args, Terminal};

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("This application only supports Linux and macOS.");

/// Application entry point for the Zepix terminal emulator.
fn main() -> ExitCode {
    let args = Args::parse();

    let conf_path = match args.command {
        Some(zepix::cmd::Commands::Run { config }) => config.unwrap_or(args.config),
        None => args.config,
    };

    if let Err(err) = Terminal::run(conf_path) {
        eprintln!("failed to run the terminal: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
